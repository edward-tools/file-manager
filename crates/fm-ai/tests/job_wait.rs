//! `job` 的 `wait_seconds` 與每個工具都可以帶的 `task`。

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::Fixture;
use fm_core::ai_job::{AiJob, JobStatus};
use fm_core::remote::{Answer, Ask, Remote as _};

fn waiting(id: u64, seconds: Option<u32>) -> Ask {
    Ask::Job {
        id,
        cancel: false,
        wait_seconds: seconds,
        again: false,
    }
}

/// 開一件交給畫面、畫面握著不做的工作。
fn held(f: &Fixture) -> (u64, Arc<AiJob>) {
    f.allow(&["A"]);
    f.app.hold.store(true, Ordering::SeqCst);
    let file = f.file("A/a.txt", "x");
    let answer = f.ask(Ask::Compress {
        output: f.path("A/a.zip").to_string_lossy().into_owned(),
        sources: vec![file.to_string_lossy().into_owned()],
        replace: false,
    });
    let Answer::Job(info) = answer else {
        panic!("應該是工作：{answer:?}");
    };
    let job = f.app.held.lock().unwrap().last().unwrap().0.clone();
    (info.id, job)
}

fn status(answer: Answer) -> JobStatus {
    match answer {
        Answer::Job(info) => info.status,
        other => panic!("{other:?}"),
    }
}

#[test]
fn waiting_returns_when_done_or_when_time_is_up_and_others_are_not_blocked() {
    let f = Fixture::new("job-wait");
    let (id, job) = held(&f);

    let started = Instant::now();
    status(f.ask(waiting(id, Some(1))));
    assert!(started.elapsed() >= Duration::from_secs(1), "時間到才回");

    let asking = std::thread::scope(|scope| {
        let waiter = scope.spawn(|| status(f.ask(waiting(id, Some(20)))));
        std::thread::sleep(Duration::from_millis(300));
        // 等的時候別的要求照樣回得了。
        let now = Instant::now();
        assert!(matches!(f.ask(Ask::State), Answer::State(_)));
        status(f.ask(waiting(id, None)));
        assert!(now.elapsed() < Duration::from_secs(5));
        job.set_status(JobStatus::WaitingUser);
        waiter.join().unwrap()
    });
    assert_eq!(asking, JobStatus::WaitingUser, "要使用者回答就立刻回");

    job.set_status(JobStatus::Running);
    let started = Instant::now();
    let done = std::thread::scope(|scope| {
        let waiter = scope.spawn(|| status(f.ask(waiting(id, Some(30)))));
        std::thread::sleep(Duration::from_millis(300));
        status(f.ask(Ask::Job {
            id,
            cancel: true,
            wait_seconds: None,
            again: false,
        }));
        job.finish_cancelled(None);
        waiter.join().unwrap()
    });
    assert_eq!(done, JobStatus::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(20));
}

/// 一次長等問了好幾段：AI 動作紀錄只多一行。
#[test]
fn one_long_wait_is_one_line_in_the_log() {
    let f = Fixture::new("job-wait-log");
    let (id, job) = held(&f);
    job.set_status(JobStatus::Running);
    let events = f.remote.events();
    std::thread::sleep(Duration::from_millis(300));
    while events.try_recv().is_ok() {}
    let call = format!(
        concat!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":"#,
            r#"{{"name":"job","arguments":{{"id":{},"wait_seconds":3}}}}}}"#
        ),
        id
    );
    let (input, mut feed) = std::io::pipe().unwrap();
    std::io::Write::write_all(&mut feed, format!("{call}\n").as_bytes()).unwrap();
    let times = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let (counted, pipe) = (times.clone(), f.pipe.clone());
    let serving = std::thread::spawn(move || {
        fm_ai::mcp::serve(
            std::io::BufReader::new(input),
            Vec::new(),
            |_, _| unreachable!("等的要求走另一條"),
            move |ask, task| {
                counted.fetch_add(1, Ordering::SeqCst);
                let mut client = fm_ai::client::Client::new(Some(pipe.clone())).unwrap();
                client.ask_task(ask, task)
            },
        )
    });
    std::thread::sleep(Duration::from_secs(5));
    drop(feed);
    serving.join().unwrap().unwrap();
    assert!(times.load(Ordering::SeqCst) >= 3);
    let mut lines = 0;
    while let Ok(event) = events.try_recv() {
        if let fm_core::remote::RemoteEvent::Log(line) = event {
            assert!(line.what.contains(&id.to_string()), "{}", line.what);
            lines += 1;
        }
    }
    assert_eq!(lines, 1);
}

/// 用戶端關掉連線：還在等的那一個不可以讓伺服器多留幾十秒。
#[test]
fn closing_the_connection_ends_the_wait_at_once() {
    let call = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":"#,
        r#"{"name":"job","arguments":{"id":1,"wait_seconds":20}}}"#,
        "\n"
    );
    let started = Instant::now();
    fm_ai::mcp::serve(
        call.as_bytes(),
        Vec::new(),
        |_, _| unreachable!("等的要求走另一條"),
        |_, _| {
            std::thread::sleep(Duration::from_secs(20));
            Answer::error(fm_core::remote::Refusal::Busy, String::new())
        },
    )
    .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}
