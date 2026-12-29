//! 完成：大小 → SHA-256 → 刷到磁碟 → 標記來源 → 改成正式檔名。

use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;

use fm_core::download::ItemState;
use sha2::{Digest, Sha256};

use super::transfer::Ended;
use super::{Job, Open, Stop, failed};
use crate::disk;
use crate::name;
use crate::progress::{self, Progress};

pub(super) fn run(job: &mut Job, open: Open, ended: Ended) -> Result<(), Stop> {
    let length = open
        .temp
        .metadata()
        .map_err(|e| failed("讀不到暫存檔", &e))?
        .len();
    let expected = job.record.total.unwrap_or(job.record.done);
    if length != expected {
        return Err(Stop::Failed("暫存檔大小不對，沒有改成正式檔名。".into()));
    }
    job.record.done = length;
    verify(job, &open)?;
    open.temp.sync_all().map_err(|e| failed("寫不進磁碟", &e))?;
    // 磁碟本來就存不了標記（FAT32、exFAT）：照樣完成，在說明裡講。
    if job.volume.streams {
        mark(job)?;
    }
    publish(job, &open.temp)?;
    let _ = disk::delete(open.progress);
    job.record.files = None;
    job.record.sha256 = None;
    job.record.url = String::new();
    job.record.total = Some(length);
    let mut notes = job.one_at_a_time().unwrap_or_default().to_string();
    if matches!(ended, Ended::Unverifiable) {
        notes.push_str("伺服器沒說大小，無法確認完整。");
    }
    if !job.volume.streams {
        notes.push_str("這顆磁碟存不了「來自網際網路」的來源標記，打開前請自己確認來源。");
    }
    job.record.note = (!notes.is_empty()).then_some(notes);
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash(job: &mut Job, file: &File) -> Result<String, Stop> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut at = 0;
    loop {
        job.check_stop()?;
        let read = file
            .seek_read(&mut buffer, at)
            .map_err(|e| failed("讀不回暫存檔", &e))?;
        if read == 0 {
            return Ok(hex(&hasher.finalize()));
        }
        hasher.update(&buffer[..read]);
        at += read as u64;
        job.report();
    }
}

fn verify(job: &mut Job, open: &Open) -> Result<(), Stop> {
    let Some(expected) = job.record.sha256.clone() else {
        return Ok(());
    };
    job.set_state(ItemState::Checking);
    if hash(job, &open.temp)?.eq_ignore_ascii_case(&expected) {
        return Ok(());
    }
    // 內容是錯的：作廢進度，按「繼續」會從頭下載。
    forget(job, open).map_err(|e| failed("寫不了進度檔", &e))?;
    Err(Stop::Failed(
        "SHA-256 不符，沒有改成正式檔名。按「繼續」重新下載。".into(),
    ))
}

fn forget(job: &Job, open: &Open) -> io::Result<()> {
    let newest = progress::load(&open.progress).map_or(open.saved.seq, |p| p.seq);
    for step in 1..=2 {
        let empty = Progress {
            seq: newest + step,
            temp: job.record.files.as_ref().map(|f| f.temp_id),
            ..Progress::default()
        };
        progress::save(job.env.disk.as_ref(), &open.progress, &empty)?;
    }
    Ok(())
}

/// 改名之前就要標好；標不了就停在暫存檔名。
fn mark(job: &Job) -> Result<(), Stop> {
    let Some(files) = &job.record.files else {
        return Err(Stop::Failed("沒有暫存檔紀錄。".into()));
    };
    let scheme = if job.url.secure { "https" } else { "http" };
    let host = if job.url.host.contains(':') {
        format!("[{}]", job.url.host)
    } else {
        job.url.host.clone()
    };
    job.env
        .disk
        .mark(&job.real.join(&files.temp), &format!("{scheme}://{host}/"))
        .map_err(|_| Stop::Failed("沒辦法標記「來自網際網路」，沒有改成正式檔名。".into()))
}

/// 正式檔名這時才決定；同名就加編號，絕不覆蓋。
fn publish(job: &mut Job, temp: &File) -> Result<(), Stop> {
    let wanted = job
        .record
        .files
        .as_ref()
        .map_or_else(|| job.record.name.clone(), |f| f.name.clone());
    for n in 0..1000 {
        let candidate = name::numbered(&wanted, n);
        if !name::is_single_component(&candidate) {
            break;
        }
        let target = job.real.join(&candidate);
        match disk::rename_new(temp, &target) {
            Ok(true) => {
                job.record.file = Some(job.record.folder.join(&candidate));
                job.record.name = candidate;
                return Ok(());
            }
            Ok(false) => {}
            // 同名的是資料夾時 Windows 回「拒絕存取」。
            Err(_) if target.is_dir() => {}
            Err(e) => return Err(failed("改不了檔名", &e)),
        }
    }
    Err(Stop::Failed("找不到可以用的檔名。".into()))
}
