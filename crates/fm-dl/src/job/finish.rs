//! 完成：大小 → SHA-256 → 刷到磁碟 → 標記來源 → 改成正式檔名。

use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;
use std::path::Path;

use fm_core::download::ItemState;
use sha2::{Digest, Sha256};

use super::probe::page_stem;
use super::transfer::Ended;
use super::{Job, Open, Stop, failed};
use crate::disk;
use crate::name;
use crate::progress::{self, Progress};

pub(super) fn run(job: &mut Job, open: Open, ended: Ended) -> Result<(), Stop> {
    let length = open
        .temp
        .metadata()
        .map_err(|e| failed(fm_core::download::Note::ReadTemp, &e))?
        .len();
    let expected = job.record.total.unwrap_or(job.record.done);
    if length != expected {
        return Err(Stop::Failed(fm_core::download::Note::TempSizeWrong.code()));
    }
    job.record.done = length;
    verify(job, &open)?;
    open.temp
        .sync_all()
        .map_err(|e| failed(fm_core::download::Note::WriteDisk, &e))?;
    // 磁碟本來就存不了標記（FAT32、exFAT）：照樣完成，在說明裡講。
    if job.volume.streams {
        mark(job)?;
    }
    // 全部寫滿了，稀疏的記號拿掉；拿不掉也只是屬性不同。
    let _ = disk::set_sparse(&open.temp, false);
    publish(job, &open.temp)?;
    let _ = disk::delete(open.progress);
    job.record.files = None;
    job.record.sha256 = None;
    job.record.url = String::new();
    job.record.total = Some(length);
    let mut notes = job.one_at_a_time().unwrap_or_default();
    if matches!(ended, Ended::Unverifiable) {
        notes.push_str(&fm_core::download::Note::SizeUnknown.code());
    }
    if !job.volume.streams {
        notes.push_str(&fm_core::download::Note::NoMarkStreams.code());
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
            .map_err(|e| failed(fm_core::download::Note::ReadBack, &e))?;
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
    forget(job, open).map_err(|e| failed(fm_core::download::Note::WriteProgress, &e))?;
    Err(Stop::Failed(fm_core::download::Note::ShaMismatch.code()))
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
        return Err(Stop::Failed(fm_core::download::Note::NoTempRecord.code()));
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
        .map_err(|_| Stop::Failed(fm_core::download::Note::MarkFailed.code()))
}

fn looks_like_html(file: &File) -> bool {
    let mut head = [0; 512];
    let read = file.seek_read(&mut head, 0).unwrap_or(0);
    is_html(&head[..read])
}

fn is_html(head: &[u8]) -> bool {
    // UTF-16（有 BOM）的網頁：標籤都是 ASCII，轉成位元組再看。
    let narrow = |little: bool| -> Vec<u8> {
        head[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let unit = match little {
                    true => u16::from_le_bytes(*pair),
                    false => u16::from_be_bytes(*pair),
                };
                u8::try_from(unit).unwrap_or(b'?')
            })
            .collect()
    };
    let text = match head {
        [0xff, 0xfe, ..] => narrow(true),
        [0xfe, 0xff, ..] => narrow(false),
        _ => head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head).to_vec(),
    };
    let text = text.trim_ascii_start().to_ascii_lowercase();
    // 標籤名稱後面要接空白、`>` 或 `/`，`<pkg>` 之類的不算 `<p>`。
    let opens = |text: &[u8], tag: &str| {
        text.strip_prefix(tag.as_bytes()).is_some_and(|rest| {
            rest.first()
                .is_none_or(|&c| c.is_ascii_whitespace() || c == b'>' || c == b'/')
        })
    };
    let doctype = text.strip_prefix(b"<!doctype").is_some_and(|rest| {
        rest.first().is_some_and(u8::is_ascii_whitespace) && opens(rest.trim_ascii_start(), "html")
    });
    let tags = [
        "<html", "<head", "<body", "<meta", "<title", "<script", "<form", "<div", "<h1", "<h2",
        "<h3", "<h4", "<h5", "<h6", "<p", "<center", "<table", "<style", "<link",
    ];
    doctype
        || text.starts_with(b"<!--")
        || tags.iter().any(|tag| opens(&text, tag))
        || text.starts_with(b"<?xml") && text.windows(5).any(|w| w == b"<html")
}

/// `report.xlsx` → `report.html`。
fn as_page(file: &str) -> String {
    let stem = Path::new(file).file_stem().and_then(|s| s.to_str());
    let page = format!("{}.html", stem.unwrap_or(file));
    name::clean(&page).unwrap_or(page)
}

/// 正式檔名這時才決定；同名就加編號，絕不覆蓋。
fn publish(job: &mut Job, temp: &File) -> Result<(), Stop> {
    let mut wanted = job
        .record
        .files
        .as_ref()
        .map_or_else(|| job.record.name.clone(), |f| f.name.clone());
    // 使用者答應照樣存的網頁，名稱要看得出是網頁。有的伺服器把 zip 標成網頁，
    // 所以看內容開頭真的像網頁才改。
    // AI 下載固定了檔名的（視窗上列的那一個）不改。
    let fixed = job
        .record
        .ai
        .as_ref()
        .is_some_and(|ai| ai.forced_name().is_some());
    if job.record.web_ok && !fixed && page_stem(&wanted).is_none() && looks_like_html(temp) {
        wanted = as_page(&wanted);
    }
    // 固定了檔名的只用那一個，被占用就不寫。
    for n in 0..if fixed { 1 } else { 1000 } {
        let candidate = name::numbered(&wanted, n);
        if !name::is_single_component(&candidate) {
            break;
        }
        job.still_allowed()?;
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
            Err(e) => return Err(failed(fm_core::download::Note::Rename, &e)),
        }
    }
    let note = match fixed {
        true => fm_core::download::Note::AiNameTaken,
        false => fm_core::download::Note::NoFreeName,
    };
    Err(Stop::Failed(note.code()))
}

#[cfg(test)]
mod tests {
    use super::is_html;

    #[test]
    fn what_counts_as_a_web_page() {
        let wide: Vec<u8> = "\u{feff}<!DOCTYPE html>"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let big: Vec<u8> = "\u{feff}<html>"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        for page in [
            &wide[..],
            &big,
            b"<!DOCTYPE   html>",
            b"<!doctype\r\nHTML PUBLIC",
            b"  <FORM action=/login>",
            b"<div class=x>",
            b"<h3>Sign in</h3>",
            b"<p>moved</p>",
            b"<center>",
            b"<table>",
            b"<style>",
            b"<link rel=icon>",
        ] {
            assert!(is_html(page), "{:?}", String::from_utf8_lossy(page));
        }
        for other in [
            &b"PK\x03\x04"[..],
            b"<pkg>",
            b"<!doctype svg>",
            b"<h7>",
            b"\xff\xfe",
            b"",
        ] {
            assert!(!is_html(other), "{other:?}");
        }
    }
}
