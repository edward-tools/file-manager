use fm_core::t;
use std::fs::File;
use std::io::{self, BufReader};

use sevenz_rust2::{ArchiveReader, EntryDecision, Error, NtTime, Password};

use super::{Catalog, Fault, Item, Kind, RawName, Sink, Source, damaged, pump, unix_time};

type Reader = ArchiveReader<BufReader<File>>;

/// 預設用滿所有核心，會吃到 2.8 GB；固定最多 8 個（小實驗第 4 節）。
fn threads() -> u32 {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 8) as u32)
}

fn fault(source: &Source, error: Error) -> Fault {
    let had_password = source.password.is_some();
    match error {
        Error::PasswordRequired => Fault::NeedPassword,
        Error::MaybeBadPassword(_) => Fault::BadPassword,
        Error::UnsupportedCompressionMethod(method) => {
            Fault::Unsupported(t!(archive::sevenz_method(&method.to_string())))
        }
        Error::MaxMemLimited { .. } => Fault::Unsupported(t!(archive::too_much_memory).into()),
        // 給了密碼之後的檢查碼錯，多半是密碼不對。
        Error::ChecksumVerificationFailed | Error::NextHeaderCrcMismatch if had_password => {
            Fault::BadPassword
        }
        other => damaged(other),
    }
}

fn open(source: &Source) -> Result<Reader, Fault> {
    let file = File::open(source.file()).map_err(damaged)?;
    let password = source
        .password
        .map_or_else(Password::empty, |p| Password::from(p.expose()));
    let mut reader =
        ArchiveReader::new(BufReader::new(file), password).map_err(|e| fault(source, e))?;
    reader.set_thread_count(threads());
    Ok(reader)
}

/// Windows 屬性的重新分析點，或高 16 位元的 Unix 模式是符號連結。
fn is_link(attributes: u32) -> bool {
    attributes & 0x400 != 0
        || (attributes & 0x8000 != 0 && (attributes >> 16) & 0o170000 == 0o120000)
}

fn time(time: NtTime) -> Option<std::time::SystemTime> {
    const UNIX_TICKS: i64 = 116_444_736_000_000_000;
    let ticks = i64::try_from(u64::from(time)).ok()? - UNIX_TICKS;
    unix_time(
        ticks.div_euclid(10_000_000),
        (ticks.rem_euclid(10_000_000) * 100) as u32,
    )
}

pub(super) fn list(source: &Source) -> Result<Catalog, Fault> {
    let reader = open(source)?;
    let archive = reader.archive();
    let items = archive
        .files
        .iter()
        .enumerate()
        .map(|(index, entry)| Item {
            name: RawName::Text(entry.name.clone()),
            kind: if entry.is_anti_item {
                Kind::Other
            } else if entry.has_windows_attributes && is_link(entry.windows_attributes) {
                Kind::Link
            } else if entry.is_directory {
                Kind::Folder
            } else {
                Kind::File
            },
            size: Some(entry.size),
            modified: entry
                .has_last_modified_date
                .then(|| time(entry.last_modified_date))
                .flatten(),
            encrypted: archive.is_file_encrypted(index),
        })
        .collect();
    Ok(Catalog {
        items,
        partial: false,
    })
}

pub(super) fn read(source: &Source, sink: &mut dyn Sink) -> Result<(), Fault> {
    let mut reader = open(source)?;
    let encrypted: Vec<bool> = {
        let archive = reader.archive();
        (0..archive.files.len())
            .map(|i| archive.is_file_encrypted(i))
            .collect()
    };
    // 回呼拿到的是清單裡那一筆的參考：用位址差算出是第幾個。
    let base = reader.archive().files.as_ptr() as usize;
    let mut stopped: Option<Fault> = None;
    let result = reader.for_each_entries_with_decision(|entry, data| {
        let size = size_of_val(entry);
        let index = (std::ptr::from_ref(entry) as usize).wrapping_sub(base) / size;
        if index >= encrypted.len() {
            stopped = Some(damaged(t!(archive::list_mismatch)));
            return Ok(EntryDecision::Stop);
        }
        let mut one = || -> Result<bool, Fault> {
            source.check()?;
            if !sink.wants_more() {
                return Ok(false);
            }
            let Some(mut writer) = sink.begin(index)? else {
                return Ok(true);
            };
            let secret = encrypted[index];
            pump(source, data, &mut writer, sink, |e: io::Error| {
                if secret {
                    Fault::BadPassword
                } else {
                    damaged(e)
                }
            })?;
            drop(writer);
            sink.finish()?;
            Ok(true)
        };
        Ok(match one() {
            Ok(true) => EntryDecision::Continue,
            Ok(false) => EntryDecision::Stop,
            Err(fault) => {
                stopped = Some(fault);
                EntryDecision::Stop
            }
        })
    });
    match (stopped, result) {
        (Some(fault), _) => Err(fault),
        (None, Err(error)) => Err(fault(source, error)),
        (None, Ok(())) => Ok(()),
    }
}
