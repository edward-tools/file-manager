//! TAR 系列，以及單獨的 GZ／BZ2／XZ／ZST（當成只有一個項目）。

use fm_core::t;
use std::cell::Cell;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::rc::Rc;

use ::tar::{Archive, Entry, EntryType};

use super::{Catalog, Fault, Item, Kind, Limit, RawName, Sink, Source, damaged, pump, unix_time};
use crate::format::{decompressor, read_fill};

/// 解壓縮層。記下它的第一個錯誤：`tar` 套件會把錯誤包過一層。
struct Stream {
    inner: Box<dyn Read>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    bytes: Rc<Cell<u64>>,
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::Error::other("cancelled"));
        }
        let n = self.inner.read(buffer)?;
        self.bytes.set(self.bytes.get() + n as u64);
        Ok(n)
    }
}

fn stream(source: &Source) -> Result<(Stream, Rc<Cell<u64>>), Fault> {
    let file = File::open(source.file()).map_err(damaged)?;
    let inner =
        decompressor(source.format, BufReader::with_capacity(1 << 20, file)).map_err(damaged)?;
    let bytes = Rc::new(Cell::new(0));
    Ok((
        Stream {
            inner,
            cancel: source.cancel.clone(),
            bytes: bytes.clone(),
        },
        bytes,
    ))
}

fn broken(source: &Source, error: io::Error) -> Fault {
    match source.check() {
        Err(cancelled) => cancelled,
        Ok(()) => damaged(error),
    }
}

fn item<R: Read>(entry: &Entry<'_, R>) -> Item {
    let bytes = entry.path_bytes().into_owned();
    let kind = match entry.header().entry_type() {
        EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => Kind::File,
        EntryType::Directory => Kind::Folder,
        EntryType::Symlink | EntryType::Link => Kind::Link,
        _ => Kind::Other,
    };
    // 舊式 TAR 用結尾的 `/` 表示資料夾。
    let kind = if kind == Kind::File && bytes.ends_with(b"/") {
        Kind::Folder
    } else {
        kind
    };
    Item {
        name: match String::from_utf8(bytes) {
            Ok(text) => RawName::Text(text),
            Err(e) => RawName::Bytes(e.into_bytes()),
        },
        kind,
        size: Some(entry.size()),
        modified: entry
            .header()
            .mtime()
            .ok()
            .and_then(|t| i64::try_from(t).ok())
            .and_then(|t| unix_time(t, 0)),
        encrypted: false,
    }
}

/// 走完所有項目之後把壓縮層讀到底，才會驗到最後的檢查碼、發現截斷。
/// 回 `false`：解出來的超過 `cap`，沒有讀完。
fn drain(source: &Source, mut stream: Stream, cap: u64) -> Result<bool, Fault> {
    let mut buffer = vec![0u8; 256 << 10];
    loop {
        if stream.bytes.get() > cap {
            return Ok(false);
        }
        match stream.read(&mut buffer) {
            Ok(0) => return Ok(true),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(broken(source, e)),
        }
    }
}

pub(super) fn list(source: &Source, limit: Limit) -> Result<Catalog, Fault> {
    let (stream, _) = stream(source)?;
    let mut archive = Archive::new(stream);
    let mut items = Vec::new();
    let mut total = 0u64;
    for entry in archive.entries().map_err(|e| broken(source, e))? {
        let entry = entry.map_err(|e| broken(source, e))?;
        total = total.saturating_add(entry.size());
        items.push(item(&entry));
        if total > limit.bytes || items.len() > limit.items {
            return Ok(Catalog {
                items,
                partial: true,
            });
        }
        source.check()?;
    }
    // 標頭、補齊與結尾的零另外給一些餘裕。
    let cap = limit
        .bytes
        .saturating_add(items.len() as u64 * 2048)
        .saturating_add(64 << 20);
    let partial = !drain(source, archive.into_inner(), cap)?;
    Ok(Catalog { items, partial })
}

pub(super) fn read(source: &Source, sink: &mut dyn Sink) -> Result<(), Fault> {
    let (stream, _) = stream(source)?;
    let mut archive = Archive::new(stream);
    let entries = archive.entries().map_err(|e| broken(source, e))?;
    for (index, entry) in entries.enumerate() {
        source.check()?;
        if !sink.wants_more() {
            return Ok(());
        }
        let mut entry = entry.map_err(|e| broken(source, e))?;
        let Some(mut writer) = sink.begin(index)? else {
            continue;
        };
        let size = entry.size();
        let written = pump(source, &mut entry, &mut writer, sink, |e| broken(source, e))?;
        // 截斷時 `tar` 套件只是讀得比較少，不回錯誤。
        if written != size {
            return Err(damaged(t!(archive::less_than_declared)));
        }
        drop(writer);
        sink.finish()?;
    }
    // 清單階段已經檢查過大小；這裡只要能取消。
    drain(source, archive.into_inner(), u64::MAX).map(drop)
}

/// 單獨壓縮的檔案：裡面的名稱用壓縮檔的主檔名。
pub(super) fn list_single(source: &Source) -> Result<Catalog, Fault> {
    // 開頭解得開才算數。
    let (mut stream, _) = stream(source)?;
    let mut head = [0u8; 512];
    read_fill(&mut stream, &mut head).map_err(|e| broken(source, e))?;
    let modified = std::fs::metadata(source.file())
        .and_then(|m| m.modified())
        .ok();
    Ok(Catalog {
        items: vec![Item {
            name: RawName::Text(crate::format::stem(source.path)),
            kind: Kind::File,
            size: None,
            modified,
            encrypted: false,
        }],
        partial: false,
    })
}

pub(super) fn read_single(source: &Source, sink: &mut dyn Sink) -> Result<(), Fault> {
    let Some(mut writer) = sink.begin(0)? else {
        return Ok(());
    };
    let (mut stream, _) = stream(source)?;
    pump(source, &mut stream, &mut writer, sink, |e| {
        broken(source, e)
    })?;
    drop(writer);
    sink.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use fm_core::archive::ArchiveFormat;

    use super::*;

    /// 檔案後面接一大段零：清單階段讀到上限就停，也要能取消。
    #[test]
    fn a_long_tail_stops_the_listing_at_the_limit() {
        let path = std::env::temp_dir().join(format!(
            "fm-archive-tail-{}.tar.gz",
            crate::staging::token()
        ));
        let mut writer =
            flate2::write::GzEncoder::new(File::create(&path).unwrap(), Default::default());
        let mut header = ::tar::Header::new_ustar();
        header.set_size(0);
        header.set_path("a").unwrap();
        header.set_cksum();
        writer.write_all(header.as_bytes()).unwrap();
        let zeros = vec![0u8; 1 << 20];
        for _ in 0..200 {
            writer.write_all(&zeros).unwrap();
        }
        writer.finish().unwrap();
        let source = Source {
            path: &path,
            format: ArchiveFormat::TarGz,
            password: None,
            cancel: Default::default(),
        };
        let limited = source.list(Limit {
            bytes: 1 << 20,
            items: 10,
        });
        assert!(limited.unwrap().partial);
        assert!(!source.list(Limit::NONE).unwrap().partial);
        source
            .cancel
            .store(true, std::sync::atomic::Ordering::Release);
        assert!(matches!(
            source.list(Limit::NONE),
            Err(Fault::Halt(crate::read::Halt::Cancelled))
        ));
        std::fs::remove_file(path).unwrap();
    }
}
