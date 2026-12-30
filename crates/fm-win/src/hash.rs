//! SHA-256：背景執行緒分塊讀，丟掉 `Receiver` 就停。只讀取。

use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use fm_core::api::ErrorKind;
use fm_core::shell::HashEvent;
use sha2::{Digest, Sha256};

use crate::{error, path};

const CHUNK: usize = 1 << 20;
/// 多久回報一次進度。
const EVERY: Duration = Duration::from_millis(100);

pub(crate) fn start(file: PathBuf) -> Receiver<HashEvent> {
    let (sender, receiver) = async_channel::unbounded();
    let worker = sender.clone();
    let spawned = thread::Builder::new()
        .name("fm-hash".into())
        .spawn(move || {
            if let Err(error) = run(&file, &worker) {
                let _ = worker.try_send(HashEvent::Failed(error::from_io(&error)));
            }
        });
    if let Err(error) = spawned {
        let _ = sender.try_send(HashEvent::Failed(error::from_io(&error)));
    }
    receiver
}

fn run(file: &std::path::Path, events: &Sender<HashEvent>) -> io::Result<()> {
    // `\\?\` 形式：長路徑、結尾的點與空白都指到同一個檔。
    let file = path::absolute(file).map_or_else(|| file.to_path_buf(), |a| a.verbatim());
    let mut reader = File::open(file)?;
    let before = reader.metadata()?;
    let total = before.len();
    let modified = before.modified()?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    let mut done = 0u64;
    let mut told = Instant::now();
    loop {
        if events.is_closed() {
            return Ok(());
        }
        let read = match reader.read(&mut buffer) {
            Ok(read) => read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
        done += read as u64;
        if told.elapsed() >= EVERY {
            told = Instant::now();
            let _ = events.try_send(HashEvent::Progress { done, total });
        }
    }
    let after = reader.metadata()?;
    if after.len() != total || after.modified()? != modified {
        let _ = events.try_send(HashEvent::Failed(error::new(
            ErrorKind::Other,
            fm_core::t!(win::changed_while_hashing),
        )));
        return Ok(());
    }
    let hex: String = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let _ = events.try_send(HashEvent::Done(hex));
    Ok(())
}
