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
        let added = allowed(
            &mut app,
            Ask::RemoteAdd {
                name: name.into(),
                host: "127.0.0.1".into(),
                user: user.clone(),
                port: Some(port),
                protocol: Some(protocol.into()),
                key: None,
                agent: false,
                start: Some(root.clone()),
                direct: false,
            },
        );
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

    let added = allowed(
        &mut app,
        Ask::RemoteAdd {
            name: "丙".into(),
            host: "127.0.0.1".into(),
            user: user.clone(),
            port: Some(42107),
            protocol: Some("ftp".into()),
            key: None,
            agent: false,
            start: Some(root.clone()),
            direct: false,
        },
    );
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

/// 要求做完為止，確認視窗一律按確定；做成、沒做成都把回覆交回去。
fn drive(app: &mut App, ask: Ask, password: &str) -> Answer {
    let answer = app.ask(ask);
    let Answer::Job(job) = answer else {
        return answer;
    };
    let start = Instant::now();
    loop {
        app.step();
        assert!(start.elapsed() < Duration::from_secs(120), "做不完");
        let dialog = app.main.read_with(&app.cx, |m, _| match &m.files.dialog {
            Some(Dialog::Ask(form)) => Some(Some(form.inputs.first().cloned())),
            Some(Dialog::AiConfirm(_)) => Some(None),
            _ => None,
        });
        match dialog {
            Some(None) => click(app, "ai-confirm-ok"),
            Some(Some(None)) => click(app, "ask-trust"),
            Some(Some(Some(input))) => {
                app.main.update_in(&mut app.cx, |m, window, cx| {
                    input.update(cx, |input, cx| input.set_value(password, window, cx));
                    m.answer_secrets(window, cx);
                });
                app.step();
            }
            None => {}
        }
        let info = app.job(job.id, false);
        if info.status.finished() {
            return match info.result {
                Some(result) => *result,
                None => Answer::Job(info),
            };
        }
    }
}

/// 本機資料夾裡所有檔案的內容。
fn contents(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for item in fs::read_dir(folder).unwrap().flatten() {
        if item.path().is_dir() {
            found.extend(contents(&item.path()));
        } else {
            found.push(String::from_utf8_lossy(&fs::read(item.path()).unwrap()).into_owned());
        }
    }
    found.sort();
    found
}

/// AI 的限定資料夾對真的 SFTP、FTP、FTPS 伺服器。
/// 先跑 `tests/docker/up.sh` 與 `tests/ftp-docker/up.sh`，並編好 `fm-net.exe`。
#[gpui_kit::test]
#[ignore = "需要 up.sh 與 ftp-docker/up.sh 起的測試容器與編好的 fm-net.exe"]
fn ai_limits_hold_on_real_servers(cx: &mut TestAppContext) {
    let creds = |folder: &str| {
        let text = fs::read_to_string(repository().join(folder).join("creds.env")).unwrap();
        let value = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .unwrap()
                .to_owned()
        };
        (value("FM_USER"), value("FM_PASS"))
    };
    let sandbox = Sandbox::new("real-limits");
    let engine = Path::new(env!("CARGO_BIN_EXE_fm")).with_file_name("fm-net.exe");
    let servers = Arc::new(fm_win::WindowsServers::with_program(
        engine,
        sandbox.root.join(".config"),
    ));
    let mut app = App::open_with(cx, sandbox, Some(servers));
    app.allow();

    for (name, container, protocol, port, from) in [
        ("甲", "fmnet-sshd", "sftp", 43122, r"target\fmnet-sftp"),
        ("乙", "fmnet-vsftpd", "ftp", 42104, r"target\fmlab"),
        (
            "丙",
            "fmnet-proftpd",
            "ftps_explicit",
            42111,
            r"target\fmlab",
        ),
    ] {
        let (user, password) = creds(from);
        let root = format!("/home/{user}/fmlim-{}", std::process::id());
        let on = |rest: &str| format!("{root}/{rest}");
        let shell = |script: &str| {
            Process::new("docker")
                .args(["exec", "-u", &user, "-w", &root, container, "sh", "-c"])
                .arg(script)
                .status()
                .unwrap()
                .success()
        };
        assert!(
            Process::new("docker")
                .args(["exec", "-u", &user, container, "mkdir", "-p", &root])
                .status()
                .unwrap()
                .success()
        );
        // 用絕對路徑：搬到別層後不會變成指向不存在位置的捷徑（ProFTPD 的清單不列那種）。
        let links =
            format!("ln -sfn {root}/out in/out_dir && ln -sfn {root}/out/secret.txt in/out_file");
        assert!(shell(&format!(
            "mkdir -p out in/sub in/.dot in/folder && printf secret > out/secret.txt && \
             printf keep > out/keep.txt && printf inside > in/file.txt && \
             printf deep > in/sub/deep.txt && printf hidden > in/.dot/h.txt && \
             printf aaa > in/folder/a.txt && ln -sfn ../../out in/folder/out_dir && \
             ln -sfn ../../out/secret.txt in/folder/out_file && {links}"
        )));
        let outside_intact = || {
            assert!(
                shell(
                    "[ \"$(cat out/secret.txt)\" = secret ] && [ \"$(cat out/keep.txt)\" = keep ]"
                ),
                "{container}：範圍外的被動到了"
            );
        };
        allowed(
            &mut app,
            Ask::RemoteAdd {
                name: name.into(),
                host: "127.0.0.1".into(),
                user: user.clone(),
                port: Some(port),
                protocol: Some(protocol.into()),
                key: None,
                agent: false,
                start: Some(root.clone()),
                direct: false,
            },
        );
        let list = |folder: Option<String>| Ask::RemoteList {
            connection: name.into(),
            folder,
            offset: 0,
        };
        let download = |app: &mut App, path: String, to: &str| {
            let local = format!("work/{protocol}-{to}");
            fs::create_dir_all(app.sandbox.path(&local)).unwrap();
            let ask = Ask::RemoteDownload {
                connection: name.into(),
                paths: vec![path],
                into: app.sandbox.text(&local),
            };
            let answer = drive(app, ask, &password);
            (answer, contents(&app.sandbox.path(&local)))
        };
        let upload =
            |app: &mut App, local: &str, data: Option<&str>, into: String, replace: bool| {
                let path = app.sandbox.path(&format!("work/{protocol}-up/{local}"));
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                let source = match data {
                    Some(data) => {
                        fs::write(&path, data).unwrap();
                        path
                    }
                    // 資料夾裡放一個跟外面同名的檔。
                    None => {
                        fs::create_dir_all(&path).unwrap();
                        fs::write(path.join("secret.txt"), "overwritten").unwrap();
                        path
                    }
                };
                let ask = Ask::RemoteUpload {
                    connection: name.into(),
                    sources: vec![source.to_str().unwrap().into()],
                    into,
                    replace,
                };
                drive(app, ask, &password)
            };
        let rename = |path: String, to: &str| Ask::RemoteRename {
            connection: name.into(),
            path,
            name: to.into(),
        };
        let delete = |paths: Vec<String>| Ask::RemoteDelete {
            connection: name.into(),
            paths,
        };
        let moved = |path: String, into: String| Ask::RemoteMove {
            connection: name.into(),
            paths: vec![path],
            into,
            replace: false,
        };
        let text = |answer: &Answer| serde_json::to_string(answer).unwrap();

        // 沒有限定：跟 1.4.1 一樣。
        let listed = page(drive(&mut app, list(Some(on("out"))), &password));
        assert_eq!(listed.entries.len(), 2, "{container}");
        let listed = page(drive(&mut app, list(Some(on("in/out_dir"))), &password));
        assert_eq!(
            listed.entries.len(),
            2,
            "{container}：沒限定時照樣跟著捷徑列"
        );
        let (_, got) = download(&mut app, on("out/secret.txt"), "free");
        assert_eq!(got, ["secret"], "{container}");
        let (answer, got) = download(&mut app, on("in/out_file"), "free-link");
        assert!(got.is_empty(), "{container}");
        assert!(text(&answer).contains("捷徑"), "{container} {answer:?}");
        let (answer, got) = download(&mut app, on("in/folder"), "free-folder");
        assert_eq!(got, ["aaa"], "{container}：資料夾裡的捷徑不跟 {answer:?}");
        let answer = upload(&mut app, "n.txt", Some("n"), on("out"), false);
        assert!(transferred(answer).complete, "{container}");
        assert!(changed(drive(&mut app, rename(on("out/n.txt"), "m.txt"), &password)).complete);
        assert!(changed(drive(&mut app, delete(vec![on("out/m.txt")]), &password)).complete);

        // 限定在 in 底下。
        let restrict = |app: &App, root: String| {
            other_window(app, |sites| {
                sites.iter_mut().find(|s| s.name == name).unwrap().ai.root = root;
            });
        };
        restrict(&app, on("in"));
        assert_eq!(
            page(drive(&mut app, list(None), &password)).folder,
            on("in")
        );
        assert_eq!(
            page(drive(&mut app, list(Some(on("in/sub"))), &password))
                .entries
                .len(),
            1,
            "{container}"
        );
        let dot = drive(&mut app, list(Some(on("in/.dot"))), &password);
        println!("{container} 點開頭的資料夾：{}", text(&dot));
        assert_eq!(page(dot).entries.len(), 1, "{container}");
        let (_, got) = download(&mut app, on("in/file.txt"), "file");
        assert_eq!(got, ["inside"], "{container}");
        let (_, got) = download(&mut app, on("in/sub/deep.txt"), "deep");
        assert_eq!(got, ["deep"], "{container}");
        for (path, to) in [
            (on("in/out_file"), "link-file"),
            (on("in/out_dir"), "link-dir"),
            (on("in/out_dir/secret.txt"), "through"),
        ] {
            let (answer, got) = download(&mut app, path.clone(), to);
            assert!(got.is_empty(), "{container} {path}");
            assert!(text(&answer).contains("捷徑"), "{container} {answer:?}");
        }
        let (answer, got) = download(&mut app, on("in/folder"), "folder");
        assert_eq!(got, ["aaa"], "{container} {answer:?}");
        assert!(text(&answer).contains("捷徑"), "{container} {answer:?}");
        for bad in [
            list(Some(on("out"))),
            list(Some(root.clone())),
            delete(vec![on("out/keep.txt")]),
            delete(vec![on("in")]),
            rename(on("out/keep.txt"), "x.txt"),
            moved(on("out/keep.txt"), on("in")),
            moved(on("in/file.txt"), on("out")),
        ] {
            let answer = drive(&mut app, bad, &password);
            assert_eq!(
                refused(&answer),
                Refusal::NotAllowed,
                "{container} {answer:?}"
            );
        }
        let (answer, got) = download(&mut app, on("out/secret.txt"), "outside");
        assert_eq!(refused(&answer), Refusal::NotAllowed, "{container}");
        assert!(got.is_empty());
        let (answer, got) = download(&mut app, on("in/../out/secret.txt"), "dots");
        assert_eq!(refused(&answer), Refusal::BadRequest, "{container}");
        assert!(got.is_empty());
        let answer = upload(&mut app, "n.txt", Some("n"), on("out"), false);
        assert_eq!(refused(&answer), Refusal::NotAllowed, "{container}");
        for bad in [
            list(Some(on("in/out_dir"))),
            moved(on("in/file.txt"), on("in/out_dir")),
            delete(vec![on("in/out_dir/keep.txt")]),
            rename(on("in/out_dir/keep.txt"), "x.txt"),
        ] {
            let answer = drive(&mut app, bad, &password);
            assert!(message(&answer).contains("捷徑"), "{container} {answer:?}");
        }
        let answer = upload(&mut app, "n.txt", Some("n"), on("in/out_dir"), false);
        assert!(message(&answer).contains("捷徑"), "{container} {answer:?}");
        outside_intact();

        // 範圍內的上傳、改名、刪除。
        let answer = upload(&mut app, "new.txt", Some("new"), on("in"), false);
        assert!(transferred(answer).complete, "{container}");
        assert!(
            changed(drive(
                &mut app,
                rename(on("in/new.txt"), "n2.txt"),
                &password
            ))
            .complete
        );
        assert!(changed(drive(&mut app, delete(vec![on("in/n2.txt")]), &password)).complete);
        assert!(shell("[ ! -e in/n2.txt ] && [ ! -e in/new.txt ]"));

        // 目的地同名的是捷徑：不准寫穿到外面。
        for (local, data, replace) in [
            ("out_file", Some("overwritten"), false),
            ("out_file", Some("overwritten"), true),
            ("out_dir", Some("overwritten"), true),
            ("out_dir", None, true),
        ] {
            // 同一個本機名稱先當檔案、再當資料夾。
            let path = app.sandbox.path(&format!("work/{protocol}-up/{local}"));
            let _ = fs::remove_file(&path);
            assert!(shell(&format!("rm -rf in/out_dir in/out_file && {links}")));
            let answer = upload(&mut app, local, data, on("in"), replace);
            println!(
                "{container} 上傳 {local} replace={replace}（資料夾={}）：{}，之後仍是捷徑={}",
                data.is_none(),
                text(&answer),
                shell(&format!("[ -L in/{local} ]")),
            );
            outside_intact();
        }

        // 捷徑本身改名、搬移、刪除：只動捷徑。
        assert!(shell(&format!("rm -rf in/out_dir in/out_file && {links}")));
        for (link, to) in [("out_file", "lf"), ("out_dir", "ld")] {
            let answer = drive(&mut app, rename(on(&format!("in/{link}")), to), &password);
            assert!(changed(answer).complete, "{container} {link}");
            assert!(shell(&format!("[ -L in/{to} ] && [ ! -L in/{link} ]")));
            let answer = drive(
                &mut app,
                moved(on(&format!("in/{to}")), on("in/sub")),
                &password,
            );
            assert!(changed(answer).complete, "{container} {link}");
            assert!(shell(&format!("[ -L in/sub/{to} ] && [ ! -L in/{to} ]")));
            outside_intact();
        }
        let answer = drive(
            &mut app,
            delete(vec![on("in/sub/lf"), on("in/sub/ld")]),
            &password,
        );
        assert!(changed(answer.clone()).complete, "{container} {answer:?}");
        assert!(shell("[ ! -L in/sub/lf ] && [ ! -L in/sub/ld ]"));
        outside_intact();
        let answer = drive(&mut app, delete(vec![on("in/folder")]), &password);
        assert!(changed(answer).complete, "{container}");
        assert!(shell("[ ! -e in/folder ]"));
        outside_intact();

        restrict(&app, String::new());
        assert!(shell("cd .. && rm -rf \"$OLDPWD\""));
        println!("{container}（{protocol}）：全部通過");
    }
    app.close();
}

/// 整個計畫裡的下載接真的 SFTP：同名另外取名，後面寫原本名稱的步驟指原本那一個；上傳也走一次。
#[gpui_kit::test]
#[ignore = "需要 up.sh 起的測試容器與編好的 fm-net.exe"]
fn a_plan_downloads_and_uploads_on_a_real_sftp_server(cx: &mut TestAppContext) {
    use fm_core::ai_plan::AskStep;
    let creds = fs::read_to_string(repository().join(r"target\fmit\creds.env")).unwrap();
    let value = |key: &str| {
        creds
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap()
            .to_owned()
    };
    let (user, password) = (value("FM_USER"), value("FM_PASS"));
    let sandbox = Sandbox::new("real-plan");
    sandbox.file("work/seed.txt", "remote");
    let engine = Path::new(env!("CARGO_BIN_EXE_fm")).with_file_name("fm-net.exe");
    let servers = Arc::new(fm_win::WindowsServers::with_program(
        engine,
        sandbox.root.join(".config"),
    ));
    let mut app = App::open_with(cx, sandbox, Some(servers));
    app.allow();
    let root = format!("/home/{user}/fmit");
    allowed(
        &mut app,
        Ask::RemoteAdd {
            name: "甲".into(),
            host: "127.0.0.1".into(),
            user: user.clone(),
            port: Some(43322),
            protocol: Some("sftp".into()),
            key: None,
            agent: false,
            start: Some(root.clone()),
            direct: false,
        },
    );
    let seed = Ask::RemoteUpload {
        connection: "甲".into(),
        sources: vec![app.sandbox.text("work/seed.txt")],
        into: root.clone(),
        replace: false,
    };
    settle(&mut app, seed, &password, true);
    app.sandbox.file("work/seed.txt", "mine");
    app.main.update(&mut app.cx, |m, cx| {
        m.toggle_ai_switch(AiSwitch::Propose, cx)
    });
    app.step();

    let ask = Ask::ProposePlan {
        steps: vec![
            AskStep::Download {
                connection: "甲".into(),
                paths: vec![format!("{root}/seed.txt")],
                into: app.sandbox.text("work"),
            },
            AskStep::Rename {
                items: vec![fm_core::remote::RenameItem {
                    path: app.sandbox.text("work/seed.txt"),
                    name: "got.txt".into(),
                }],
            },
            AskStep::Compress {
                output: app.sandbox.text("work/got.zip"),
                sources: vec![app.sandbox.text("work/got.txt")],
                replace: false,
            },
            AskStep::Upload {
                connection: "甲".into(),
                sources: vec![app.sandbox.text("work/got.zip")],
                into: format!("{root}/dest"),
            },
        ],
    };
    let Answer::Job(job) = app.ask(ask) else {
        panic!("應該是背景工作");
    };
    app.surface();
    app.arm();
    let main = app.main.clone();
    app.cx
        .update(|window, cx| main.update(cx, |m, cx| m.answer_plan(true, window, cx)));
    let info = app.finished(job.id);
    let Answer::Plan(report) = result(info) else {
        panic!("應該是計畫的結果");
    };
    assert!(report.complete, "{report:?}");
    assert_eq!(app.sandbox.read("work/seed (2).txt"), "remote");
    assert_eq!(app.sandbox.read("work/got.txt"), "mine");
    let zip = fs::read(app.sandbox.path("work/got.zip")).unwrap();
    assert_eq!(
        remote_sha("fmit-sftp", &format!("{root}/dest/got.zip")),
        Some(sha(&zip))
    );
    app.close();
}
