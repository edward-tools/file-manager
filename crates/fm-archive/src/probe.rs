//! 開始前的檢查：列清單、驗密碼、看有沒有超過上限。

use fm_core::t;
use std::cell::Cell;
use std::io::{self, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use fm_core::archive::{ArchiveEntry, ArchiveFormat, Need, Secret};

use crate::protocol::{ListJob, Listed, Stop};
use crate::read::{Catalog, Fault, Halt, Kind, Limit, Sink, Source};
use crate::{HIGH_BYTES, MANY_ITEMS, RATIO, format, long_path, plan, suspicious};

pub struct Probed {
    pub entries: Vec<ArchiveEntry>,
    pub listed: Listed,
}

/// 壓縮檔大小；分卷 RAR 是整組合計。
fn packed_size(path: &Path, format: ArchiveFormat) -> u64 {
    let size = |p: &Path| std::fs::metadata(long_path(p)).map_or(0, |m| m.len());
    if format == ArchiveFormat::Rar {
        let first = rars::volume_name::find_first(path);
        let set = rars::volume_name::find_set(first.as_deref().unwrap_or(path));
        if !set.is_empty() {
            return set.iter().map(|p| size(p)).sum();
        }
    }
    size(path)
}

/// 丟掉內容，但超過 `left` 就停：壓縮檔宣告的大小可能是假的。
struct Capped {
    left: u64,
    over: Rc<Cell<bool>>,
}

impl Write for Capped {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self.left.checked_sub(data.len() as u64) {
            Some(left) => {
                self.left = left;
                Ok(data.len())
            }
            None => {
                self.over.set(true);
                Err(io::Error::other("too much"))
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 只接一個項目、丟掉內容：驗密碼與檢查碼用。
struct One {
    index: usize,
    seen: bool,
    /// 這一項最多解出多少。
    most: u64,
    over: Rc<Cell<bool>>,
}

impl Sink for One {
    fn begin(&mut self, index: usize) -> Result<Option<Box<dyn Write>>, Halt> {
        if index != self.index {
            return Ok(None);
        }
        self.seen = true;
        Ok(Some(Box::new(Capped {
            left: self.most,
            over: self.over.clone(),
        })))
    }

    fn finish(&mut self) -> Result<(), Halt> {
        Ok(())
    }

    fn halted(&mut self) -> Option<Halt> {
        self.over
            .get()
            .then(|| Halt::Failed(t!(archive::more_than_declared).into()))
    }

    fn wants_more(&self) -> bool {
        !self.seen
    }
}

fn source_of<'a>(
    job: &'a ListJob,
    format: ArchiveFormat,
    password: Option<&'a Secret>,
    cancel: &Arc<AtomicBool>,
) -> Source<'a> {
    Source {
        path: &job.archive,
        format,
        password,
        cancel: cancel.clone(),
    }
}

pub fn run(job: &ListJob, cancel: Arc<AtomicBool>) -> Result<Probed, Stop> {
    let format = format::detect(&long_path(&job.archive))
        .map_err(|e| Stop::Failed(t!(archive::cannot_open(&e.to_string()))))?
        .ok_or_else(|| Stop::Failed(t!(archive::unknown_format).into()))?;
    let packed = packed_size(&job.archive, format);
    let limit = if job.allow_large {
        Limit::NONE
    } else {
        Limit {
            bytes: HIGH_BYTES.max(packed.saturating_mul(RATIO)),
            items: MANY_ITEMS,
        }
    };
    let source = |password| source_of(job, format, password, &cancel);
    // 先不帶密碼；標頭加密的才需要拿密碼來列。
    let mut used: Option<usize> = None;
    let mut catalog: Result<Catalog, Fault> = source(None).list(limit);
    for (at, password) in job.passwords.iter().enumerate() {
        if !matches!(catalog, Err(Fault::NeedPassword | Fault::BadPassword)) {
            break;
        }
        catalog = source(Some(password)).list(limit);
        used = Some(at);
    }
    let catalog = match catalog {
        Ok(catalog) => catalog,
        Err(Fault::NeedPassword | Fault::BadPassword) => {
            return Ok(Probed {
                entries: Vec::new(),
                listed: Listed {
                    format,
                    encoding: job.encoding,
                    legacy_names: false,
                    total: 0,
                    items: 0,
                    packed,
                    need: Some(Need::Password {
                        wrong: !job.passwords.is_empty(),
                    }),
                    password: None,
                },
            });
        }
        Err(fault) => return Err(fault.stop()),
    };
    let total = catalog
        .items
        .iter()
        .filter_map(|i| i.size)
        .fold(0u64, u64::saturating_add);
    let mut need = None;
    // 列清單時讀到上限就停了（例如 TAR 後面塞了一大段）。
    if catalog.partial && total <= limit.bytes && catalog.items.len() <= MANY_ITEMS {
        need = Some(Need::HighRatio {
            unpacked: limit.bytes,
            packed,
        });
    } else if !job.allow_large {
        if catalog.items.len() > MANY_ITEMS {
            need = Some(Need::TooMany {
                items: catalog.items.len() as u64,
            });
        } else if suspicious(total, packed) {
            need = Some(Need::HighRatio {
                unpacked: total,
                packed,
            });
        }
    }
    let locked = catalog
        .items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.encrypted && i.kind == Kind::File)
        .min_by_key(|(_, i)| (i.size.unwrap_or(u64::MAX) == 0, i.size))
        .map(|(index, _)| index);
    if job.verify
        && need.is_none()
        && let Some(index) = locked
    {
        let ceiling = if job.allow_large {
            u64::MAX
        } else {
            HIGH_BYTES.max(packed.saturating_mul(RATIO))
        };
        let most = catalog.items[index].size.unwrap_or(ceiling).min(ceiling);
        let works = |password: &Secret| -> Result<bool, Stop> {
            let mut sink = One {
                index,
                seen: false,
                most,
                over: Rc::default(),
            };
            match source_of(job, format, Some(password), &cancel).read(&mut sink) {
                Ok(()) => Ok(sink.seen),
                Err(Fault::NeedPassword | Fault::BadPassword) => Ok(false),
                Err(fault) => Err(fault.stop()),
            }
        };
        let mut good = None;
        for (at, password) in job.passwords.iter().enumerate() {
            if works(password)? {
                good = Some(at);
                break;
            }
        }
        used = good;
        if good.is_none() {
            need = Some(Need::Password {
                wrong: !job.passwords.is_empty(),
            });
        }
    }
    // 要先問過使用者的大清單不送回去；答應之後（`allow_large`）才送。
    let (entries, encoding, legacy_names) = if need.is_some() && catalog.items.len() > MANY_ITEMS {
        (Vec::new(), job.encoding, false)
    } else {
        plan::entries(&catalog.items, job.encoding)
    };
    let total = entries
        .iter()
        .filter_map(|entry| entry.size)
        .fold(0, u64::saturating_add);
    Ok(Probed {
        listed: Listed {
            format,
            encoding,
            legacy_names,
            total,
            items: entries.len(),
            packed,
            need,
            password: used,
        },
        entries,
    })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};

    use super::*;
    use crate::staging;

    /// 驗密碼只解到上限：宣告的大小是假的、套件又不管時也不會一直解下去。
    #[test]
    fn checking_a_password_stops_at_the_ceiling() {
        let path = std::env::temp_dir().join(format!("fm-archive-cap-{}.zip", staging::token()));
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        writer
            .start_file("zeros", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&vec![0u8; 8 << 20]).unwrap();
        writer.finish().unwrap();
        let mut sink = One {
            index: 0,
            seen: false,
            most: 10,
            over: Rc::default(),
        };
        let source = Source {
            path: &path,
            format: ArchiveFormat::Zip,
            password: None,
            cancel: Arc::default(),
        };
        let result = source.read(&mut sink);
        assert!(
            matches!(&result, Err(Fault::Halt(Halt::Failed(r))) if r.contains("宣告的多")),
            "{result:?}"
        );
        fs::remove_file(path).unwrap();
    }
}
