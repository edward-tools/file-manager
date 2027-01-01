//! 手動檢查用：`probe list|places|preview|thumb|watch <路徑>`。
//!
//! `list` 的路徑可以是 `thispc`、`\\伺服器` 或資料夾；`watch` 可以多給秒數（預設 30）。

use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use fm_core::api::{Backend, ListEvent, Location, Preview, WatchEvent};
use fm_win::WindowsBackend;

fn location(text: &str) -> Location {
    if text.eq_ignore_ascii_case("thispc") {
        return Location::ThisPc;
    }
    match text.strip_prefix(r"\\") {
        Some(rest) if !rest.trim_end_matches('\\').contains('\\') => {
            Location::Server(rest.trim_end_matches('\\').to_string())
        }
        _ => Location::Folder(text.into()),
    }
}

fn list(backend: &WindowsBackend, target: &str) -> bool {
    let start = Instant::now();
    let events = backend.list(&location(target));
    let (mut total, mut batches) = (0, 0);
    let mut shown = Vec::new();
    while let Ok(event) = events.recv_blocking() {
        match event {
            ListEvent::Batch(batch) => {
                batches += 1;
                println!("[{:?}] 批次 {batches}：{} 筆", start.elapsed(), batch.len());
                total += batch.len();
                shown.extend(batch);
                shown.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
                shown.truncate(20);
            }
            ListEvent::Slow => println!("[{:?}] 等待回應", start.elapsed()),
            ListEvent::Done => {
                for e in &shown {
                    println!(
                        "  {:?} {} | {:?} | {} | {:?}",
                        e.kind, e.display, e.size, e.type_name, e.flags
                    );
                }
                println!("[{:?}] 完成，共 {total} 筆", start.elapsed());
                return true;
            }
            ListEvent::Failed(failure) => {
                println!(
                    "[{:?}] 失敗（已收 {total} 筆）{:?} {}",
                    start.elapsed(),
                    failure.kind,
                    failure.message
                );
                return false;
            }
        }
    }
    false
}

fn run(command: &str, target: &str, seconds: u64) -> bool {
    let backend = WindowsBackend::new();
    let start = Instant::now();
    let path = Path::new(target);
    match command {
        "list" => list(&backend, target),
        "places" => match backend.places(u32::MAX).recv_blocking() {
            Ok(Ok(places)) => {
                for p in places {
                    println!("  {:?} {} → {:?}", p.kind, p.display, p.location);
                }
                println!("耗時 {:?}", start.elapsed());
                true
            }
            other => {
                println!("失敗：{other:?}");
                false
            }
        },
        "preview" => match backend.preview(path, 1024).recv_blocking() {
            Ok(Ok(Preview::Text {
                text,
                encoding,
                truncated,
            })) => {
                let head: String = text.chars().take(500).collect();
                println!(
                    "文字 {encoding}，{} 位元組，截斷={truncated}，耗時 {:?}\n{head}",
                    text.len(),
                    start.elapsed()
                );
                true
            }
            Ok(Ok(Preview::Image { bitmap, original })) => {
                println!(
                    "圖片 原始 {original:?} → {}×{}，耗時 {:?}",
                    bitmap.width,
                    bitmap.height,
                    start.elapsed()
                );
                true
            }
            other => {
                println!("失敗（{:?}）：{other:?}", start.elapsed());
                false
            }
        },
        "thumb" => match backend.thumbnail(path, 256).recv_blocking() {
            Ok(Ok(b)) => {
                println!("縮圖 {}×{}，耗時 {:?}", b.width, b.height, start.elapsed());
                true
            }
            other => {
                println!(
                    "失敗（{:?}）：{:?}",
                    start.elapsed(),
                    other.map(|r| r.err())
                );
                false
            }
        },
        "watch" => {
            let events = backend.watch(path);
            println!("監看 {seconds} 秒");
            while start.elapsed() < Duration::from_secs(seconds) {
                match events.try_recv() {
                    Ok(WatchEvent::Changed) => println!("[{:?}] Changed", start.elapsed()),
                    Ok(WatchEvent::Names(names)) => {
                        println!("[{:?}] Names {names:?}", start.elapsed())
                    }
                    Ok(WatchEvent::Lost) => {
                        println!("[{:?}] Lost", start.elapsed());
                        break;
                    }
                    Err(_) => thread::sleep(Duration::from_millis(20)),
                }
            }
            true
        }
        _ => {
            println!("未知的指令：{command}");
            false
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("");
    let target = args.get(1).map(String::as_str);
    if command.is_empty() || (command != "places" && target.is_none()) {
        println!("用法：probe list|places|preview|thumb|watch <路徑> [watch 秒數]");
        return ExitCode::from(2);
    }
    let seconds = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
    if run(command, target.unwrap_or(""), seconds) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
