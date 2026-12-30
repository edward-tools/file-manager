use fm_core::t;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::time::SystemTime;

use zip::result::ZipError;
use zip::{CompressionMethod, ExtraField, ZipArchive};

use super::{
    Catalog, Fault, Item, Kind, RawName, Sink, Source, damaged, local_time, pump, unix_time,
};

type Archive = ZipArchive<BufReader<File>>;

fn open(source: &Source) -> Result<Archive, Fault> {
    let file = File::open(source.file()).map_err(damaged)?;
    ZipArchive::new(BufReader::new(file)).map_err(fault)
}

fn fault(error: ZipError) -> Fault {
    match error {
        ZipError::InvalidPassword => Fault::BadPassword,
        ZipError::UnsupportedArchive(what) if what == ZipError::PASSWORD_REQUIRED => {
            Fault::NeedPassword
        }
        ZipError::UnsupportedArchive(what) => {
            Fault::Unsupported(t!(archive::zip_unsupported(&what)))
        }
        other => damaged(other),
    }
}

/// 解得開的壓縮法。其他的只略過那一項。
fn supported(method: CompressionMethod) -> bool {
    matches!(
        method,
        CompressionMethod::Stored
            | CompressionMethod::Deflated
            | CompressionMethod::Deflate64
            | CompressionMethod::Bzip2
            | CompressionMethod::Lzma
            | CompressionMethod::Zstd
    )
}

/// 中央目錄裡完全同名、被套件併成一項而讀不到的名稱（套件只留最後一個）。
/// 目錄讀不下去就停：主要的清單仍由套件提供。
fn repeated(source: &Source, start: u64, kept: usize) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let Ok(mut file) = File::open(source.file()) else {
        return found;
    };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return found;
    }
    let mut reader = BufReader::new(file);
    let mut seen = HashSet::new();
    let mut records = 0usize;
    let mut head = [0u8; 46];
    while records < 2_000_000
        && !source.cancelled()
        && reader.read_exact(&mut head).is_ok()
        && head.starts_with(b"PK\x01\x02")
    {
        records += 1;
        let at = |i: usize| usize::from(u16::from_le_bytes([head[i], head[i + 1]]));
        let mut name = vec![0; at(28)];
        if reader.read_exact(&mut name).is_err()
            || reader.seek_relative((at(30) + at(32)) as i64).is_err()
        {
            break;
        }
        if !seen.insert(name.clone()) {
            found.push(name);
        }
    }
    // 套件留下的項目數跟記錄數一樣，就沒有東西不見。
    found.truncate(records.saturating_sub(kept));
    found
}

/// NTFS 或延伸時間欄位比 DOS 時間準。
fn modified(file: &zip::read::ZipFile<'_, BufReader<File>>) -> Option<SystemTime> {
    const UNIX_TICKS: i64 = 116_444_736_000_000_000;
    for field in file.extra_data_fields() {
        match field {
            ExtraField::Ntfs(times) => {
                let ticks = times.mtime() as i64 - UNIX_TICKS;
                return unix_time(
                    ticks.div_euclid(10_000_000),
                    (ticks.rem_euclid(10_000_000) * 100) as u32,
                );
            }
            ExtraField::ExtendedTimestamp(times) => {
                if let Some(seconds) = times.mod_time() {
                    return unix_time(i64::from(seconds), 0);
                }
            }
            _ => {}
        }
    }
    let t = file.last_modified()?;
    local_time(
        i32::from(t.year()),
        u32::from(t.month()),
        u32::from(t.day()),
        u32::from(t.hour()),
        u32::from(t.minute()),
        u32::from(t.second()),
    )
}

pub(super) fn list(source: &Source) -> Result<Catalog, Fault> {
    let mut archive = open(source)?;
    let mut items = Vec::with_capacity(archive.len().min(1 << 20));
    for index in 0..archive.len() {
        source.check()?;
        let file = archive.by_index_raw(index).map_err(fault)?;
        let raw = file.name_raw();
        // 有 UTF-8 旗標（或 0x7075 欄位）時，套件解出來的就是 UTF-8。
        let name = match (std::str::from_utf8(raw), file.name()) {
            (Ok(utf8), Ok(shown)) if utf8 == shown => RawName::Text(utf8.to_string()),
            _ => RawName::Bytes(raw.to_vec()),
        };
        let kind = if file.is_symlink() {
            Kind::Link
        } else if file.is_dir() {
            Kind::Folder
        } else if !supported(file.compression()) {
            Kind::Unsupported
        } else {
            Kind::File
        };
        items.push(Item {
            name,
            kind,
            size: Some(file.size()),
            modified: modified(&file),
            encrypted: file.encrypted(),
        });
    }
    // 排在最後，`read` 不會走到它們。
    for raw in repeated(source, archive.central_directory_start(), archive.len()) {
        items.push(Item {
            name: match String::from_utf8(raw) {
                Ok(text) => RawName::Text(text),
                Err(e) => RawName::Bytes(e.into_bytes()),
            },
            kind: Kind::Duplicate,
            size: Some(0),
            modified: None,
            encrypted: false,
        });
    }
    Ok(Catalog {
        items,
        partial: false,
    })
}

pub(super) fn read(source: &Source, sink: &mut dyn Sink) -> Result<(), Fault> {
    let mut archive = open(source)?;
    for index in 0..archive.len() {
        source.check()?;
        if !sink.wants_more() {
            break;
        }
        let encrypted = archive.by_index_raw(index).map_err(fault)?.encrypted();
        let Some(mut writer) = sink.begin(index)? else {
            continue;
        };
        let password = source.password.map(|p| p.expose().as_bytes());
        let mut file = match (encrypted, password) {
            (true, Some(password)) => archive.by_index_decrypt(index, password).map_err(fault)?,
            (true, None) => return Err(Fault::NeedPassword),
            (false, _) => archive.by_index(index).map_err(fault)?,
        };
        // 舊式加密的錯密碼有時到檢查碼才發現。
        pump(source, &mut file, &mut writer, sink, |e| {
            if encrypted {
                Fault::BadPassword
            } else {
                damaged(e)
            }
        })?;
        drop(writer);
        sink.finish()?;
    }
    Ok(())
}
