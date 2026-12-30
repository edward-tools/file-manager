//! 工作行程本體（`fm.exe --archive-worker`）。訊息格式見 [`crate::protocol`]。

use fm_core::t;
use std::io::{self, BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use crate::extract::{self, Hooks};
use crate::protocol::{FromWorker, Stop, ToWorker};
use crate::{compress, probe};

/// 清單分批送。
const BATCH: usize = 2000;
const NAMES: usize = 4 << 20;
/// 主程式不在之後，最多再花這麼久收尾。
const LINGER: Duration = Duration::from_secs(20);

fn send(message: &FromWorker) {
    let Ok(mut line) = serde_json::to_vec(message) else {
        return;
    };
    line.push(b'\n');
    let mut out = io::stdout().lock();
    // 寫不出去代表主程式不在了；stdin 那邊會收尾。
    let _ = out.write_all(&line).and_then(|()| out.flush());
}

fn read_line(input: &mut impl BufRead) -> Option<ToWorker> {
    let mut line = String::new();
    match input.read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => serde_json::from_str(&line).ok(),
    }
}

/// 回傳值是行程的結束代碼。
pub fn run() -> i32 {
    let mut input = io::BufReader::new(io::stdin());
    let Some(job) = read_line(&mut input) else {
        return 2;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let orphaned = Arc::new(AtomicBool::new(false));
    let (answer, answers) = mpsc::channel::<bool>();
    {
        let (cancel, orphaned) = (cancel.clone(), orphaned.clone());
        thread::spawn(move || {
            loop {
                match read_line(&mut input) {
                    Some(ToWorker::Cancel) => {
                        cancel.store(true, Ordering::Release);
                        let _ = answer.send(false);
                    }
                    Some(ToWorker::Answer { go }) => {
                        let _ = answer.send(go);
                    }
                    Some(_) => {}
                    None => break,
                }
            }
            orphaned.store(true, Ordering::Release);
            cancel.store(true, Ordering::Release);
            drop(answer);
            thread::sleep(LINGER);
            std::process::exit(3);
        });
    }
    match job {
        ToWorker::List(job) => match probe::run(&job, cancel) {
            Ok(probed) => {
                // 一行不要太長：名稱很長時提早分批。
                let mut batch = Vec::new();
                let mut names = 0;
                for entry in probed.entries {
                    names += entry.path.len();
                    batch.push(entry);
                    if batch.len() >= BATCH || names >= NAMES {
                        send(&FromWorker::Entries(std::mem::take(&mut batch)));
                        names = 0;
                    }
                }
                if !batch.is_empty() {
                    send(&FromWorker::Entries(batch));
                }
                send(&FromWorker::Listed(probed.listed));
            }
            Err(stop) => send(&FromWorker::Error(stop)),
        },
        ToWorker::Extract(job) => {
            let report = extract::run(&job, hooks(cancel, answers));
            if !orphaned.load(Ordering::Acquire) {
                send(&FromWorker::Extracted(report));
            }
        }
        ToWorker::Compress(job) => {
            let mut last = Instant::now();
            let report = compress::run(
                &job,
                compress::Hooks {
                    cancel,
                    progress: Box::new(move |bytes, total| {
                        if last.elapsed() >= Duration::from_millis(100) || bytes == total {
                            last = Instant::now();
                            send(&FromWorker::Progress {
                                bytes,
                                count: total,
                            });
                        }
                    }),
                },
            );
            if !orphaned.load(Ordering::Acquire) {
                send(&FromWorker::Packed(report));
            }
        }
        ToWorker::Answer { .. } | ToWorker::Cancel => {
            send(&FromWorker::Error(Stop::Failed(
                t!(archive::no_work).into(),
            )));
            return 2;
        }
    }
    0
}

fn hooks(cancel: Arc<AtomicBool>, answers: Receiver<bool>) -> Hooks {
    Hooks {
        cancel,
        ask: Box::new(move |need| {
            send(&FromWorker::Ask(need));
            answers.recv().unwrap_or(false)
        }),
        progress: Box::new(|bytes, count| send(&FromWorker::Progress { bytes, count })),
    }
}
