//! RAR 只讀（`rars`）。套件的回呼是「給我一個寫入端」，寫入端在內容驗過後才會被 `flush`。

use fm_core::t;
use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::path::PathBuf;
use std::rc::Rc;

use rars::{
    Archive, ArchiveMember, ArchiveReadOptions, ArchiveReader, ErrorKind, ExtractionDecision,
};

use super::{Catalog, Fault, Halt, Item, Kind, RawName, Sink, Source, damaged, unix_time};

/// 字典上限：超過的不解（解開要的記憶體跟字典一樣大）。
const DICTIONARY: u64 = 1 << 30;

fn options<'a>(source: &Source<'a>) -> ArchiveReadOptions<'a> {
    let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 8));
    ArchiveReadOptions::with_optional_password(source.password.map(|p| p.expose().as_bytes()))
        .with_max_rar50_dictionary_bytes(DICTIONARY)
        .with_threads(threads)
}

fn fault(source: &Source, encrypted: bool, error: rars::Error) -> Fault {
    if source.cancelled() {
        return Halt::Cancelled.into();
    }
    match error.kind() {
        ErrorKind::PasswordRequired => Fault::NeedPassword,
        ErrorKind::BadPassword => Fault::BadPassword,
        // RAR4 的錯密碼有時報成檢查碼錯。
        ErrorKind::ChecksumMismatch if encrypted => Fault::BadPassword,
        ErrorKind::UnsupportedFeature | ErrorKind::UnsupportedFormat => {
            Fault::Unsupported(t!(archive::rar_unsupported(&error.to_string())))
        }
        ErrorKind::ResourceLimit => {
            Fault::Unsupported(t!(archive::rar_resources(&error.to_string())))
        }
        _ => damaged(error),
    }
}

fn open(source: &Source) -> Result<Vec<Archive>, Fault> {
    let path: PathBuf =
        rars::volume_name::find_first(source.path).unwrap_or_else(|| source.path.to_path_buf());
    let mut set = rars::volume_name::find_set(&path);
    if set.is_empty() {
        set = vec![path];
    }
    set.iter()
        .map(|volume| {
            ArchiveReader::read_path_with_options(crate::long_path(volume), options(source))
                .map_err(|e| fault(source, source.password.is_some(), e))
        })
        .collect()
}

fn text(bytes: Vec<u8>) -> RawName {
    match String::from_utf8(bytes) {
        Ok(text) => RawName::Text(text),
        Err(e) => RawName::Bytes(e.into_bytes()),
    }
}

/// 每個檔案一筆（分卷的接續段不算），附原始名稱。
fn members(volumes: &[Archive]) -> Vec<(ArchiveMember, Item)> {
    volumes
        .iter()
        .flat_map(Archive::members)
        .filter(|m| !m.meta.is_split_before)
        .map(|m| {
            let kind = if m.meta.is_redirection {
                Kind::Link
            } else if m.meta.is_directory {
                Kind::Folder
            } else {
                Kind::File
            };
            let name = m
                .decoded_name(None)
                .map_or_else(|_| m.meta.name.clone(), |n| n.into_owned());
            let item = Item {
                name: text(name),
                kind,
                size: Some(m.meta.unpacked_size),
                modified: m
                    .meta
                    .modification_time()
                    .and_then(|t| unix_time(t.unix_seconds(), t.nanoseconds())),
                encrypted: m.meta.is_encrypted,
            };
            (m, item)
        })
        .collect()
}

pub(super) fn list(source: &Source) -> Result<Catalog, Fault> {
    let volumes = open(source)?;
    Ok(Catalog {
        items: members(&volumes)
            .into_iter()
            .map(|(_, item)| item)
            .collect(),
        partial: false,
    })
}

struct Out {
    inner: Box<dyn Write>,
    verified: Rc<Cell<bool>>,
}

impl Write for Out {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.inner.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()?;
        self.verified.set(true);
        Ok(())
    }
}

/// 目前開著的那一項：前一項在開下一項或整個成功時才算完成。
#[derive(Default)]
struct Current {
    open: bool,
    verified: Rc<Cell<bool>>,
}

impl Current {
    fn close(&mut self, sink: &mut dyn Sink) -> Result<(), Halt> {
        if std::mem::take(&mut self.open) {
            sink.finish()?;
        }
        Ok(())
    }

    fn start(&mut self, sink: &mut dyn Sink, index: usize) -> Result<Option<Box<dyn Write>>, Halt> {
        let Some(inner) = sink.begin(index)? else {
            return Ok(None);
        };
        self.open = true;
        self.verified = Rc::default();
        Ok(Some(Box::new(Out {
            inner,
            verified: self.verified.clone(),
        })))
    }
}

pub(super) fn read(source: &Source, sink: &mut dyn Sink) -> Result<(), Fault> {
    let volumes = open(source)?;
    let list = members(&volumes);
    let encrypted = list.iter().any(|(_, item)| item.encrypted);
    let current = RefCell::new(Current::default());
    let mut halted: Option<Halt> = None;
    let sink = RefCell::new(sink);
    let stop = |halt: Halt, halted: &mut Option<Halt>| {
        *halted = Some(halt);
        rars::Error::from(io::Error::other("stopped"))
    };
    let mut next = 0;
    let result = if let [only] = volumes.as_slice() {
        only.extract_with_control(options(source), |member| {
            let mut sink = sink.borrow_mut();
            let mut current = current.borrow_mut();
            current
                .close(&mut **sink)
                .map_err(|h| stop(h, &mut halted))?;
            if source.cancelled() {
                return Err(stop(Halt::Cancelled, &mut halted));
            }
            let index = next;
            next += 1;
            if !sink.wants_more() {
                return Ok(ExtractionDecision::Stop);
            }
            if list
                .get(index)
                .is_none_or(|(m, _)| m.meta.name != member.meta.name)
            {
                return Err(rars::Error::from(io::Error::other(t!(
                    archive::list_mismatch
                ))));
            }
            // 連結不建立。
            if member.meta.is_redirection {
                return Ok(ExtractionDecision::Skip);
            }
            match current.start(&mut **sink, index) {
                Ok(Some(writer)) => Ok(ExtractionDecision::Extract(writer)),
                Ok(None) => Ok(ExtractionDecision::Skip),
                Err(h) => Err(stop(h, &mut halted)),
            }
        })
        .map(drop)
    } else {
        rars::extract_volumes_to_with_options(&volumes, options(source), |meta| {
            let mut sink = sink.borrow_mut();
            let mut current = current.borrow_mut();
            current
                .close(&mut **sink)
                .map_err(|h| stop(h, &mut halted))?;
            if source.cancelled() {
                return Err(stop(Halt::Cancelled, &mut halted));
            }
            // 多卷時套件不回報連結，照名稱往後找。
            let found = list
                .iter()
                .skip(next)
                .position(|(m, _)| !m.meta.is_redirection && m.meta.name == meta.name)
                .ok_or_else(|| rars::Error::from(io::Error::other(t!(archive::list_mismatch))))?;
            let index = next + found;
            next = index + 1;
            match current.start(&mut **sink, index) {
                Ok(Some(writer)) => Ok(writer),
                Ok(None) => Ok(Box::new(io::sink()) as Box<dyn Write>),
                Err(h) => Err(stop(h, &mut halted)),
            }
        })
    };
    let sink = sink.into_inner();
    let mut current = current.into_inner();
    if let Some(halt) = halted.or_else(|| sink.halted()) {
        return Err(halt.into());
    }
    match result {
        Ok(()) => Ok(current.close(sink)?),
        Err(error) => {
            // 出錯時，只有已經驗過的那一項算完成。
            if current.verified.get() {
                current.close(sink)?;
            }
            Err(fault(source, encrypted, error))
        }
    }
}
