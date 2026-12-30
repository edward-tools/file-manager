//! ISO 直接解開。先 UDF；確定不是 UDF 才用 ISO 9660（橋接片的 ISO 9660 那一側，
//! 超過 4 GB 的檔會被靜默截斷）。UDF 2.50 解不了，請使用者改用掛載。
//!
//! `hadris-udf` 只拿來列目錄：它的 `read_file` 會把整個檔放進記憶體，讀內容自己寫
//! （照 ECMA-167 的 File Entry 與配置描述子）。

use fm_core::t;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};

use hadris_iso::file::EntryType;
use hadris_iso::read::IsoImage;
use hadris_udf::UdfVolume;

use super::{
    Catalog, Fault, Item, Kind, RawName, Sink, Source, damaged, local_time, pump, unix_time,
};

const SECTOR: u64 = 2048;
const DEEPEST: usize = 64;
/// 目錄項目上限：惡意映像不讓它無限長下去。
const MOST: usize = 1 << 20;
fn use_mount() -> &'static str {
    t!(archive::use_mount)
}

/// 一個檔的內容在哪裡。
enum Data {
    None,
    /// 直接寫在 File Entry 裡。
    Embedded(Vec<u8>),
    /// （在映像裡的位置，長度）；位置是 `None` 表示一段零。
    Runs(Vec<(Option<u64>, u64)>),
}

struct Found {
    item: Item,
    where_: Place,
}

enum Place {
    Folder,
    /// UDF 的 File Entry 在分割區裡的第幾塊。
    Udf(u32),
    Iso(Data),
}

struct Image {
    file: File,
    length: u64,
    /// UDF 分割區起點（磁區）。
    partition: u64,
    found: Vec<Found>,
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    bytes
        .get(at..at + 2)
        .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn le64(bytes: &[u8], at: usize) -> u64 {
    u64::from(le32(bytes, at)) | u64::from(le32(bytes, at + 4)) << 32
}

/// 映像裡有沒有 UDF 的辨識描述子。
fn has_udf(file: &mut File) -> io::Result<bool> {
    let mut head = [0u8; 6];
    for sector in 16..48 {
        file.seek(SeekFrom::Start(sector * SECTOR))?;
        if file.read_exact(&mut head).is_err() {
            break;
        }
        if matches!(&head[1..6], b"NSR02" | b"NSR03") {
            return Ok(true);
        }
    }
    Ok(false)
}

struct Entry {
    /// ICB 標籤的類型是符號連結。
    link: bool,
    size: u64,
    modified: Option<std::time::SystemTime>,
    data: Data,
}

/// ECMA-167 的時間：時區、年、月、日、時、分、秒。
fn udf_time(bytes: &[u8]) -> Option<std::time::SystemTime> {
    let zone = le16(bytes, 0);
    let year = i32::from(le16(bytes, 2) as i16);
    let [month, day, hour, minute, second] =
        [4, 5, 6, 7, 8].map(|at| u32::from(bytes.get(at).copied().unwrap_or(0)));
    // 低 12 位元是相對 UTC 的分鐘（有號）；-2047 表示沒有指定。
    let offset = i64::from((zone << 4) as i16 >> 4);
    if offset == -2047 {
        return local_time(year, month, day, hour, minute, second);
    }
    let utc = chrono::NaiveDate::from_ymd_opt(year, month, day)?
        .and_hms_opt(hour, minute, second)?
        .and_utc()
        .timestamp();
    unix_time(utc - offset * 60, 0)
}

impl Image {
    fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), Fault> {
        self.file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| self.file.read_exact(buffer))
            .map_err(damaged)
    }

    fn run(&self, sector: u64, length: u64) -> Result<(Option<u64>, u64), Fault> {
        let offset = sector * SECTOR;
        if offset.saturating_add(length) > self.length {
            return Err(damaged(t!(archive::iso_outside)));
        }
        Ok((Some(offset), length))
    }

    /// 讀 File Entry（261）或 Extended File Entry（266）。
    fn udf_entry(&mut self, block: u32) -> Result<Entry, Fault> {
        let mut sector = [0u8; SECTOR as usize];
        self.read_at((self.partition + u64::from(block)) * SECTOR, &mut sector)?;
        let (base, attributes, descriptors, time) = match le16(&sector, 0) {
            261 => (176, le32(&sector, 168), le32(&sector, 172), 84),
            266 => (216, le32(&sector, 208), le32(&sector, 212), 92),
            tag => return Err(damaged(t!(archive::iso_file_entry(tag)))),
        };
        let size = le64(&sector, 56);
        // ICB 標籤（16 起）的 FileType（+11）：12 是符號連結。
        let link = sector[27] == 12;
        let modified = udf_time(&sector[time..time + 12]);
        let start = base + attributes as usize;
        let list = start
            .checked_add(descriptors as usize)
            .and_then(|end| sector.get(start..end))
            .ok_or_else(|| damaged(t!(archive::iso_descriptor_range)))?
            .to_vec();
        let step = match le16(&sector, 34) & 7 {
            0 => 8,
            1 => 16,
            3 => {
                let embedded = usize::try_from(size)
                    .ok()
                    .and_then(|n| list.get(..n))
                    .ok_or_else(|| damaged(t!(archive::iso_embedded_short)))?;
                return Ok(Entry {
                    link,
                    size,
                    modified,
                    data: Data::Embedded(embedded.to_vec()),
                });
            }
            kind => return Err(Fault::Unsupported(t!(archive::iso_allocation(kind)))),
        };
        Ok(Entry {
            link,
            size,
            modified,
            data: Data::Runs(self.udf_runs(list, step, size)?),
        })
    }

    fn udf_runs(
        &mut self,
        mut list: Vec<u8>,
        step: usize,
        size: u64,
    ) -> Result<Vec<(Option<u64>, u64)>, Fault> {
        let mut runs = Vec::new();
        let (mut left, mut at, mut hops) = (size, 0, 0);
        while left > 0 && at + step <= list.len() {
            let raw = le32(&list, at);
            let (length, kind) = (u64::from(raw & 0x3FFF_FFFF), raw >> 30);
            let block = u64::from(le32(&list, at + 4));
            at += step;
            if length == 0 {
                break;
            }
            if kind == 3 {
                // Allocation Extent Descriptor：描述子接在別的地方。
                hops += 1;
                if hops > 10_000 {
                    return Err(damaged(t!(archive::iso_descriptor_loop)));
                }
                let mut sector = [0u8; SECTOR as usize];
                self.read_at((self.partition + block) * SECTOR, &mut sector)?;
                if le16(&sector, 0) != 258 {
                    return Err(damaged(t!(archive::iso_descriptor_next)));
                }
                list = 24usize
                    .checked_add(le32(&sector, 20) as usize)
                    .and_then(|end| sector.get(24..end))
                    .ok_or_else(|| damaged(t!(archive::iso_descriptor_next_range)))?
                    .to_vec();
                at = 0;
                continue;
            }
            let length = length.min(left);
            // 1、2：沒有記錄的區段，內容是零。
            runs.push(if kind == 0 {
                self.run(self.partition + block, length)?
            } else {
                (None, length)
            });
            if runs.len() > MOST {
                return Err(damaged(t!(archive::iso_too_many_runs)));
            }
            left -= length;
        }
        if left > 0 {
            return Err(damaged(t!(archive::iso_incomplete)));
        }
        Ok(runs)
    }

    fn push(
        &mut self,
        name: String,
        folder: bool,
        where_: Place,
        size: u64,
        modified: Option<std::time::SystemTime>,
    ) -> Result<(), Fault> {
        if self.found.len() >= MOST {
            return Err(damaged(t!(archive::iso_too_many_items)));
        }
        self.found.push(Found {
            item: Item {
                name: RawName::Text(name),
                kind: if folder { Kind::Folder } else { Kind::File },
                size: Some(size),
                modified,
                encrypted: false,
            },
            where_,
        });
        Ok(())
    }
}

/// 目錄裡的名稱不能自己帶路徑分隔。
fn joined(parent: &str, name: &str) -> String {
    let name = name.replace(['/', '\\'], "\u{1}");
    if parent.is_empty() {
        // `..` 之類的留給名稱檢查擋。
        name
    } else {
        format!("{parent}/{name}")
    }
}

fn walk_udf(
    source: &Source,
    image: &mut Image,
    volume: &UdfVolume<BufReader<File>>,
) -> Result<(), Fault> {
    let root = volume
        .root_dir()
        .map_err(|_| Fault::Unsupported(use_mount().into()))?;
    let mut seen = HashSet::new();
    let mut pending = vec![(String::new(), root, 0)];
    while let Some((parent, folder, depth)) = pending.pop() {
        for entry in folder.entries() {
            source.check()?;
            if entry.is_parent() {
                continue;
            }
            let path = joined(&parent, entry.name());
            let block = entry.icb.logical_block_num;
            if entry.is_dir() {
                let modified = image.udf_entry(block)?.modified;
                image.push(path.clone(), true, Place::Folder, 0, modified)?;
                if depth >= DEEPEST || !seen.insert(block) {
                    return Err(damaged(t!(archive::iso_too_deep)));
                }
                let inner = volume.read_directory(&entry.icb).map_err(damaged)?;
                pending.push((path, inner, depth + 1));
            } else {
                let found = image.udf_entry(block)?;
                image.push(path, false, Place::Udf(block), found.size, found.modified)?;
                if let Some(last) = image.found.last_mut()
                    && found.link
                {
                    last.item.kind = Kind::Link;
                }
            }
        }
    }
    Ok(())
}

/// 紀錄裡的時間：年（自 1900）、月、日、時、分、秒、時區（15 分鐘一格）。
fn iso_time(header: &[u8]) -> Option<std::time::SystemTime> {
    let t = header.get(18..25)?;
    let utc = chrono::NaiveDate::from_ymd_opt(1900 + i32::from(t[0]), t[1].into(), t[2].into())?
        .and_hms_opt(t[3].into(), t[4].into(), t[5].into())?
        .and_utc()
        .timestamp();
    unix_time(utc - i64::from(t[6] as i8) * 15 * 60, 0)
}

fn walk_iso(source: &Source, image: &mut Image) -> Result<(), Fault> {
    let file = File::open(source.file()).map_err(damaged)?;
    let iso = IsoImage::open(BufReader::new(file)).map_err(damaged)?;
    let root = iso
        .root_dirs()
        .try_best_choice()
        .ok_or_else(|| damaged(t!(archive::iso_no_directory)))?;
    let joliet = matches!(root.entry_type(), EntryType::Joliet { .. });
    let mut seen = HashSet::new();
    let mut pending = vec![(String::new(), root.dir_ref(), 0)];
    while let Some((parent, folder, depth)) = pending.pop() {
        for entry in iso.open_dir(folder).entries() {
            source.check()?;
            let entry = entry.map_err(damaged)?;
            if entry.is_special() {
                continue;
            }
            let rock = entry.rrip.as_ref();
            let name = if joliet {
                // 套件的 `display_name` 不解 Joliet，自己用 UTF-16BE。
                let units: Vec<u16> = entry
                    .name()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            } else {
                entry.display_name().into_owned()
            };
            let mut name = match name.rsplit_once(';') {
                Some((base, version)) if version.bytes().all(|c| c.is_ascii_digit()) => {
                    base.to_string()
                }
                _ => name,
            };
            // 單純 ISO 9660 沒有副檔名的檔名帶結尾的點。
            if rock.and_then(|r| r.alternate_name.as_ref()).is_none() && !joliet {
                name.truncate(name.trim_end_matches('.').len());
            }
            let path = joined(&parent, &name);
            let modified = iso_time(entry.header().to_bytes());
            if rock.is_some_and(|r| r.symlink_target.is_some()) {
                image.push(path, false, Place::Folder, 0, modified)?;
                if let Some(last) = image.found.last_mut() {
                    last.item.kind = Kind::Link;
                }
            } else if entry.is_directory() {
                image.push(path.clone(), true, Place::Folder, 0, modified)?;
                let inner = entry.as_dir_ref(&iso).map_err(damaged)?;
                if depth >= DEEPEST || !seen.insert(inner.extent.0) {
                    return Err(damaged(t!(archive::iso_too_deep)));
                }
                pending.push((path, inner, depth + 1));
            } else {
                let mut runs = Vec::new();
                let mut size = 0u64;
                for extent in entry.extents() {
                    let length = u64::from(extent.length);
                    runs.push(image.run(extent.sector.0 as u64, length)?);
                    size += length;
                }
                image.push(path, false, Place::Iso(Data::Runs(runs)), size, modified)?;
            }
        }
    }
    Ok(())
}

fn open(source: &Source) -> Result<Image, Fault> {
    let mut file = File::open(source.file()).map_err(damaged)?;
    let length = file.metadata().map_err(damaged)?.len();
    let udf = has_udf(&mut file).map_err(damaged)?;
    let mut image = Image {
        file,
        length,
        partition: 0,
        found: Vec::new(),
    };
    if udf {
        let reader = File::open(source.file()).map_err(damaged)?;
        // 是 UDF 但開不了：不可以退回 ISO 9660。
        let volume = UdfVolume::open(BufReader::new(reader))
            .map_err(|_| Fault::Unsupported(use_mount().into()))?;
        image.partition = u64::from(volume.info().partition_start);
        walk_udf(source, &mut image, &volume)?;
    } else {
        walk_iso(source, &mut image)?;
    }
    Ok(image)
}

pub(super) fn list(source: &Source) -> Result<Catalog, Fault> {
    Ok(Catalog {
        items: open(source)?.found.into_iter().map(|f| f.item).collect(),
        partial: false,
    })
}

/// 依序讀出幾段。
struct Runs<'a> {
    file: &'a mut File,
    runs: std::vec::IntoIter<(Option<u64>, u64)>,
    now: (Option<u64>, u64),
}

impl Read for Runs<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while self.now.1 == 0 {
            let Some(next) = self.runs.next() else {
                return Ok(0);
            };
            if let Some(offset) = next.0 {
                self.file.seek(SeekFrom::Start(offset))?;
            }
            self.now = next;
        }
        let want = buffer
            .len()
            .min(usize::try_from(self.now.1).unwrap_or(usize::MAX));
        let n = if self.now.0.is_some() {
            let n = self.file.read(&mut buffer[..want])?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            n
        } else {
            buffer[..want].fill(0);
            want
        };
        self.now.1 -= n as u64;
        Ok(n)
    }
}

pub(super) fn read(source: &Source, sink: &mut dyn Sink) -> Result<(), Fault> {
    let mut image = open(source)?;
    let found = std::mem::take(&mut image.found);
    for (index, found) in found.into_iter().enumerate() {
        source.check()?;
        if !sink.wants_more() {
            break;
        }
        let Some(mut writer) = sink.begin(index)? else {
            continue;
        };
        let data = match found.where_ {
            Place::Folder => Data::None,
            Place::Udf(block) => image.udf_entry(block)?.data,
            Place::Iso(data) => data,
        };
        match data {
            Data::None => {}
            Data::Embedded(bytes) => {
                pump(source, &mut bytes.as_slice(), &mut writer, sink, damaged)?;
            }
            Data::Runs(runs) => {
                let mut reader = Runs {
                    file: &mut image.file,
                    runs: runs.into_iter(),
                    now: (None, 0),
                };
                pump(source, &mut reader, &mut writer, sink, damaged)?;
            }
        }
        drop(writer);
        sink.finish()?;
    }
    Ok(())
}
