//! 真的 `fm-net.exe` 接容器裡的 SFTP、明確式 FTPS，全部經 AI 的管道做。容器見 `up.sh`。

use std::process::Command as Process;

use fm_core::remote::JobStatus;
use sha2::{Digest, Sha256};

use super::*;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

fn sha(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 固定花樣、不會整塊重複的內容。
fn noise(length: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    (0..length)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) as u8
        })
        .collect()
}

/// 容器裡的檔案雜湊；沒有這個檔案回 `None`。
fn remote_sha(container: &str, path: &str) -> Option<String> {
    let out = Process::new("docker")
        .args(["exec", container, "sha256sum", path])
        .output()
        .unwrap();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout)[..64].to_string())
}

fn exists(container: &str, path: &str) -> bool {
    Process::new("docker")
        .args(["exec", container, "test", "-e", path])
        .status()
        .unwrap()
        .success()
}

/// 要求做完為止：主機確認與密碼照實回答，AI 的確認視窗按 `yes`。回傳結果與視窗上的字。
fn settle(app: &mut App, ask: Ask, password: &str, yes: bool) -> (Answer, Vec<String>) {
    let mut shown = Vec::new();
    let answer = app.ask(ask);
    let Answer::Job(job) = answer else {
        return (answer, shown);
    };
    let start = Instant::now();
    loop {
        app.step();
        assert!(start.elapsed() < Duration::from_secs(120), "做不完");
        let dialog = app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
            Some(Dialog::Ask(form)) => Some(Some(form.inputs.first().cloned())),
            Some(Dialog::AiConfirm(card)) => {
                shown.extend(card.lines.iter().chain(&card.warnings).cloned());
                Some(None)
            }
            _ => None,
        });
        match dialog {
            Some(Some(None)) => click(app, "ask-trust"),
            Some(Some(Some(input))) => {
                app.main.update_in(&mut app.cx, |m, window, cx| {
                    input.update(cx, |input, cx| input.set_value(password, window, cx));
                    m.answer_secrets(window, cx);
                });
                app.step();
            }
            Some(None) if yes => click(app, "ai-confirm-ok"),
            Some(None) => click(app, "dialog-cancel"),
            None => {}
        }
        let info = app.job(job.id, false);
        if info.status.finished() {
            if !yes {
                assert_eq!(info.status, JobStatus::Cancelled, "{info:?}");
                return (Answer::Job(info), shown);
            }
            assert_eq!(info.status, JobStatus::Done, "{info:?}");
            return (result(info), shown);
        }
    }
}

#[gpui_kit::test]
#[ignore = "需要 up.sh 起的測試容器與編好的 fm-net.exe"]
fn real_servers_work_through_the_ai_pipe(cx: &mut TestAppContext) {
    let creds = fs::read_to_string(repository().join(r"target\fmit\creds.env")).unwrap();
    let value = |key: &str| {
        creds
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap()
            .to_owned()
    };
    let (user, password) = (value("FM_USER"), value("FM_PASS"));
    let sandbox = Sandbox::new("real-servers");
    let engine = Path::new(env!("CARGO_BIN_EXE_fm")).with_file_name("fm-net.exe");
    let servers = Arc::new(fm_win::WindowsServers::with_program(
        engine,
        sandbox.root.join(".config"),
    ));
    let mut app = App::open_with(cx, sandbox, Some(servers));
    app.allow();

    let small = noise(1_500, 1);
    let big = noise(24 * 1024 * 1024, 2);
    let inner = noise(70_000, 3);
    let newer = noise(2_000, 4);
    for (name, data) in [
        ("work/up/small.bin", &small),
        ("work/up/big.bin", &big),
        ("work/up/folder/sub/inner.bin", &inner),
        ("work/newer/renamed.bin", &newer),
    ] {
        let path = app.sandbox.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    for (name, container, protocol, port) in [
        ("甲", "fmit-sftp", "sftp", 43322),
        ("乙", "fmit-ftps", "ftps_explicit", 43321),
    ] {
        let root = format!("/home/{user}/fmit");
        let on = |rest: &str| format!("{root}/{rest}");
        let hash = |rest: &str| remote_sha(container, &on(rest));
        let added = added(app.ask(Ask::RemoteAdd {
            name: name.into(),
            host: "127.0.0.1".into(),
            user: user.clone(),
            port: Some(port),
            protocol: Some(protocol.into()),
            key: None,
            agent: false,
            start: Some(root.clone()),
            direct: false,
        }));
        assert!(!added.existed);
        let run = |app: &mut App, ask: Ask, yes: bool| settle(app, ask, &password, yes);

        let (listed, _) = run(&mut app, list(name), true);
        assert_eq!(page(listed).entries.len(), 1, "{container}");

        let upload = |sources: Vec<String>, replace: bool| Ask::RemoteUpload {
            connection: name.into(),
            sources,
            into: root.clone(),
            replace,
        };
        let sources = ["work/up/small.bin", "work/up/big.bin", "work/up/folder"]
            .map(|s| app.sandbox.text(s))
            .to_vec();
        let (done, _) = run(&mut app, upload(sources, false), true);
        assert!(transferred(done).complete, "{container}");
        assert_eq!(hash("small.bin"), Some(sha(&small)), "{container}");
        assert_eq!(hash("big.bin"), Some(sha(&big)), "{container}");
        assert_eq!(
            hash("folder/sub/inner.bin"),
            Some(sha(&inner)),
            "{container}"
        );

        let local = format!("work/got-{protocol}");
        fs::create_dir_all(app.sandbox.path(&local)).unwrap();
        let download = Ask::RemoteDownload {
            connection: name.into(),
            paths: vec![root.clone()],
            into: app.sandbox.text(&local),
        };
        let (done, _) = run(&mut app, download, true);
        assert!(transferred(done).complete, "{container}");
        for (file, data) in [
            ("small.bin", &small),
            ("big.bin", &big),
            ("folder/sub/inner.bin", &inner),
        ] {
            let got = fs::read(app.sandbox.path(&format!("{local}/fmit/{file}"))).unwrap();
            assert_eq!(sha(&got), sha(data), "{container} {file}");
        }

        let (done, _) = run(
            &mut app,
            Ask::RemoteRename {
                connection: name.into(),
                path: on("small.bin"),
                name: "renamed.bin".into(),
            },
            true,
        );
        assert!(changed(done).complete, "{container}");
        assert_eq!(hash("renamed.bin"), Some(sha(&small)), "{container}");
        assert!(!exists(container, &on("small.bin")));

        let (done, shown) = run(
            &mut app,
            Ask::RemoteDelete {
                connection: name.into(),
                paths: vec![on("folder")],
            },
            true,
        );
        assert!(changed(done).complete, "{container}");
        assert!(!exists(container, &on("folder")), "{container}");
        let shown = shown.join("\n");
        assert!(shown.contains("裡面有 1 個檔案、1 個資料夾"), "{shown}");
        println!("{shown}");

        let (done, _) = run(
            &mut app,
            Ask::RemoteMove {
                connection: name.into(),
                paths: vec![on("big.bin")],
                into: on("dest"),
                replace: false,
            },
            true,
        );
        assert!(changed(done).complete, "{container}");
        assert_eq!(hash("dest/big.bin"), Some(sha(&big)), "{container}");
        assert!(!exists(container, &on("big.bin")));

        let newer_source = vec![app.sandbox.text("work/newer/renamed.bin")];
        run(&mut app, upload(newer_source.clone(), true), false);
        assert_eq!(hash("renamed.bin"), Some(sha(&small)), "{container}");
        let (done, _) = run(&mut app, upload(newer_source, true), true);
        assert!(transferred(done).complete, "{container}");
        assert_eq!(hash("renamed.bin"), Some(sha(&newer)), "{container}");
        println!("{container}（{protocol}）：全部通過");
    }
    assert!(
        app.said.iter().all(|s| !s.contains(&password)),
        "回覆裡不可以有密碼"
    );
    app.close();
}

/// 伺服器不准改名與刪除（`ftp-docker` 的 vsftpd 42107，限速）：AI 上傳的新檔、同名、只差大小寫、
/// 中途取消、傳到一半關窗。
#[gpui_kit::test]
#[ignore = "需要 ftp-docker/up.sh 起的測試容器與編好的 fm-net.exe"]
fn real_norename_server_through_the_ai_pipe(cx: &mut TestAppContext) {
    let creds = fs::read_to_string(repository().join(r"target\fmlab\creds.env")).unwrap();
    let value = |key: &str| {
        creds
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap()
            .to_owned()
    };
    let (user, password) = (value("FM_USER"), value("FM_PASS"));
    let sandbox = Sandbox::new("real-norename");
    let engine = Path::new(env!("CARGO_BIN_EXE_fm")).with_file_name("fm-net.exe");
    let servers = Arc::new(fm_win::WindowsServers::with_program(
        engine,
        sandbox.root.join(".config"),
    ));
    let mut app = App::open_with(cx, sandbox, Some(servers));
    app.allow();

    let container = "fmnet-vsftpd";
    let root = format!("/home/{user}/fmai-{}", std::process::id());
    let on = |rest: &str| format!("{root}/{rest}");
    let in_container = |script: &str| {
        let status = Process::new("docker")
            .args(["exec", "-u", &user, container, "sh", "-c", script])
            .status()
            .unwrap();
        assert!(status.success(), "{script}");
    };
    in_container(&format!("mkdir -p {root}"));

    let first = noise(3_000, 11);
    let newer = noise(4_000, 12);
    let upper = noise(5_000, 13);
    let big = noise(40 * 1024 * 1024, 14);
    let write = |app: &App, name: &str, data: &[u8]| {
        let path = app.sandbox.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
        app.sandbox.text(name)
    };

    let added = added(app.ask(Ask::RemoteAdd {
        name: "丙".into(),
        host: "127.0.0.1".into(),
        user: user.clone(),
        port: Some(42107),
        protocol: Some("ftp".into()),
        key: None,
        agent: false,
        start: Some(root.clone()),
        direct: false,
    }));
    assert!(!added.existed);
    let upload = |source: String, replace: bool| Ask::RemoteUpload {
        connection: "丙".into(),
        sources: vec![source],
        into: root.clone(),
        replace,
    };

    // 新檔：不用確認。這次才發現不能改名不能刪：檔案傳好了，暫存檔留著要說。
    let source = write(&app, "work/a/same.bin", &first);
    let (done, shown) = settle(&mut app, upload(source, false), &password, true);
    let done = transferred(done);
    assert!(shown.is_empty(), "{shown:?}");
    let reason = done.failed.first().map_or("", |f| f.reason.as_str());
    assert!(
        done.complete || reason.starts_with("檔案已經傳好了。"),
        "{done:?}"
    );
    assert_eq!(remote_sha(container, &on("same.bin")), Some(sha(&first)));

    // 同名、沒要求取代：略過。
    let source = write(&app, "work/b/same.bin", &newer);
    let (done, _) = settle(&mut app, upload(source.clone(), false), &password, true);
    assert_eq!(transferred(done).skipped_total, 1);
    assert_eq!(remote_sha(container, &on("same.bin")), Some(sha(&first)));

    // 同名、要求取代：確認一次就蓋掉。
    let (done, shown) = settle(&mut app, upload(source, true), &password, true);
    let said = shown.join("\n");
    assert_eq!(said.matches("會蓋掉：").count(), 1, "{said}");
    assert!(said.contains("取代時會直接蓋掉原檔"), "{said}");
    assert!(transferred(done).complete, "{said}");
    assert_eq!(remote_sha(container, &on("same.bin")), Some(sha(&newer)));

    // 只差大小寫（這台分大小寫）：是另一個檔案，原本的不動。
    let source = write(&app, "work/c/SAME.bin", &upper);
    let (done, shown) = settle(&mut app, upload(source, true), &password, true);
    assert!(transferred(done).complete);
    assert!(shown.join("\n").contains("不會蓋掉任何東西"), "{shown:?}");
    assert_eq!(remote_sha(container, &on("SAME.bin")), Some(sha(&upper)));
    assert_eq!(remote_sha(container, &on("same.bin")), Some(sha(&newer)));

    // 傳到一半停下來：原檔已經被蓋了一半，又刪不掉，AI 要知道是哪個檔。
    let begin = |app: &mut App, name: &str| {
        in_container(&format!("echo original > {root}/{name}"));
        let source = write(app, &format!("work/big/{name}"), &big);
        let id = job_of(&app.ask(upload(source, true))).id;
        app.until("確認視窗", |m| {
            matches!(m.files.dialog, Some(Dialog::AiConfirm(_)))
        });
        click(app, "ai-confirm-ok");
        let start = Instant::now();
        loop {
            app.step();
            let size = Process::new("docker")
                .args(["exec", container, "stat", "-c", "%s", &on(name)])
                .output()
                .unwrap();
            let size: u64 = String::from_utf8_lossy(&size.stdout)
                .trim()
                .parse()
                .unwrap_or(0);
            if size > 2 * 1024 * 1024 {
                return id;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "沒有開始傳");
        }
    };
    // AI 收到的原因：寫得出是遠端哪個檔，沒有本機路徑與伺服器原文。
    let check = |app: &App, done: &JobInfo, name: &str| {
        let reasons = match done.result.as_deref() {
            Some(Answer::Transferred(done)) => done
                .failed
                .iter()
                .map(|f| f.reason.clone())
                .chain(done.notes.clone())
                .collect::<Vec<_>>()
                .join("\n"),
            Some(Answer::Error { message, .. }) => message.clone(),
            other => panic!("{other:?}"),
        };
        println!("{name}（{:?}）：{reasons}", done.status);
        assert!(reasons.contains(&on(name)), "{reasons}");
        for private in ["550", "Permission denied", &app.sandbox.text("work")] {
            assert!(!reasons.contains(private), "{reasons}");
        }
    };

    let id = begin(&mut app, "cancel.bin");
    app.job(id, true);
    let done = app.finished(id);
    check(&app, &done, "cancel.bin");

    // 傳到一半關窗。
    let id = begin(&mut app, "close.bin");
    let jobs = app.main.read_with(&app.cx, |m, _| m.ai_remote_jobs());
    let closed = app
        .main
        .update_in(&mut app.cx, |m, window, cx| m.request_close(window, cx));
    assert!(!closed);
    app.step();
    let asked = app.main.read_with(&app.cx, |m, _| m.closing_remote_text());
    assert!(
        asked.contains("正在直接蓋掉的原檔會不完整或不見"),
        "{asked}"
    );
    click(&mut app, "close-transfers");
    let job = jobs.iter().find(|j| j.info().id == id).unwrap().clone();
    let start = Instant::now();
    while !job.info().status.finished() {
        app.step();
        assert!(start.elapsed() < Duration::from_secs(60), "停不下來");
    }
    check(&app, &job.info(), "close.bin");
    in_container(&format!("rm -rf {root}"));
    app.close();
}
