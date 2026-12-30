//! 這是哪一種壓縮檔。先看檔頭，看不出來才看副檔名。

use fm_core::t;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use fm_core::archive::ArchiveFormat;

use crate::long_path;

/// 只看名稱（右鍵選單用，不碰磁碟）。
pub fn by_extension(name: &str) -> Option<ArchiveFormat> {
    use ArchiveFormat::*;
    let name = name.to_lowercase();
    let ends = |suffix: &str| name.ends_with(suffix);
    Some(if ends(".tar.gz") || ends(".tgz") {
        TarGz
    } else if ends(".tar.bz2") || ends(".tbz2") || ends(".tbz") {
        TarBz2
    } else if ends(".tar.xz") || ends(".txz") {
        TarXz
    } else if ends(".tar.zst") || ends(".tzst") {
        TarZst
    } else if ends(".zip") {
        Zip
    } else if ends(".7z") {
        SevenZ
    } else if ends(".rar") {
        Rar
    } else if ends(".tar") {
        Tar
    } else if ends(".gz") {
        Gz
    } else if ends(".bz2") {
        Bz2
    } else if ends(".xz") {
        Xz
    } else if ends(".zst") {
        Zst
    } else if ends(".iso") {
        Iso
    } else {
        return None;
    })
}

/// 打開檔案看檔頭。認不出來回 `None`。
pub fn detect(path: &Path) -> io::Result<Option<ArchiveFormat>> {
    use ArchiveFormat::*;
    let mut file = File::open(long_path(path))?;
    let mut head = [0u8; 512];
    let length = read_fill(&mut file, &mut head)?;
    let head = &head[..length];
    let named = by_extension(&path.file_name().unwrap_or_default().to_string_lossy());
    // ISO 的內容開頭可能是任何東西（開機磁區），副檔名說是 ISO 就看 16 號磁區。
    if named == Some(Iso) && is_disc(&mut file)? {
        return Ok(Some(Iso));
    }
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return Ok(Some(Zip));
    }
    if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Ok(Some(SevenZ));
    }
    if head.starts_with(b"Rar!\x1a\x07") || head.starts_with(b"RE~^") {
        return Ok(Some(Rar));
    }
    let wrapped = if head.starts_with(&[0x1f, 0x8b]) {
        Some((Gz, TarGz))
    } else if head.starts_with(b"BZh") {
        Some((Bz2, TarBz2))
    } else if head.starts_with(b"\xfd7zXZ\0") {
        Some((Xz, TarXz))
    } else if head.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        Some((Zst, TarZst))
    } else {
        None
    };
    if let Some((single, tar)) = wrapped {
        // 解開開頭看裡面是不是 TAR；解不開就照副檔名（損壞的錯誤之後由讀取時回報）。
        file.seek(SeekFrom::Start(0))?;
        let mut inner = [0u8; 512];
        let peeked = decompressor(single, BufReader::new(file))
            .and_then(|mut reader| read_fill(&mut reader, &mut inner));
        return Ok(Some(match peeked {
            Ok(n) if is_tar_header(&inner[..n]) => tar,
            _ if named == Some(tar) => tar,
            _ => single,
        }));
    }
    if is_tar_header(head) {
        return Ok(Some(Tar));
    }
    if is_disc(&mut file)? {
        return Ok(Some(Iso));
    }
    // 前面接了別的東西的 ZIP、舊式沒有 ustar 的 TAR。
    Ok(named.filter(|f| matches!(f, Zip | Tar | Rar)))
}

/// 解掉外層壓縮。`format` 是 `Gz`／`Bz2`／`Xz`／`Zst` 或對應的 TAR。
pub(crate) fn decompressor(
    format: ArchiveFormat,
    input: BufReader<File>,
) -> io::Result<Box<dyn Read>> {
    use ArchiveFormat::*;
    Ok(match format {
        Gz | TarGz => Box::new(flate2::bufread::MultiGzDecoder::new(input)),
        Bz2 | TarBz2 => Box::new(bzip2::bufread::MultiBzDecoder::new(input)),
        Xz | TarXz => Box::new(lzma_rust2::XzReader::new(input, true)),
        Zst | TarZst => Box::new(zstd::stream::read::Decoder::with_buffer(input)?),
        _ => Box::new(input),
    })
}

/// 解壓後資料夾的名稱：去掉壓縮的副檔名與分卷編號。
pub fn stem(path: &Path) -> String {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let lower = name.to_lowercase();
    let mut kept = None;
    for suffix in [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".tbz", ".txz", ".tzst",
        ".zip", ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".zst", ".iso",
    ] {
        if lower.ends_with(suffix) {
            kept = name.get(..name.len() - suffix.len());
            if suffix == ".rar" {
                kept = kept.map(without_part_number);
            }
            break;
        }
    }
    let kept = match kept {
        Some(kept) => kept,
        None => name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem),
    };
    let kept = kept.trim_end_matches(['.', ' ']);
    // 去掉副檔名後可能變成保留名稱（例如 `con.zip`）。
    if crate::names::segments(kept).is_ok_and(|parts| parts.len() == 1) {
        kept.to_string()
    } else {
        t!(archive::extract_fallback).to_string()
    }
}

/// `名稱.part01` → `名稱`。
fn without_part_number(stem: &str) -> &str {
    match stem.rsplit_once('.') {
        Some((base, part))
            if part.len() > 4
                && part.as_bytes()[..4].eq_ignore_ascii_case(b"part")
                && part[4..].bytes().all(|b| b.is_ascii_digit()) =>
        {
            base
        }
        _ => stem,
    }
}

pub(crate) fn read_fill(reader: &mut dyn Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut length = 0;
    while length < buffer.len() {
        match reader.read(&mut buffer[length..]) {
            Ok(0) => break,
            Ok(n) => length += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(length)
}

fn is_tar_header(head: &[u8]) -> bool {
    head.len() >= 263 && &head[257..262] == b"ustar"
}

fn is_disc(file: &mut File) -> io::Result<bool> {
    let mut sector = [0u8; 8];
    // ISO 9660 的主描述區在 16 號磁區；UDF 的辨識序列也從那裡開始。
    file.seek(SeekFrom::Start(16 * 2048))?;
    let length = read_fill(file, &mut sector)?;
    Ok(length >= 6 && matches!(&sector[1..6], b"CD001" | b"BEA01" | b"NSR02" | b"NSR03"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems() {
        let of = |name: &str| stem(Path::new(name));
        assert_eq!(of("C:\\x\\報告.zip"), "報告");
        assert_eq!(of("a.tar.gz"), "a");
        assert_eq!(of("a.part01.rar"), "a");
        assert_eq!(of("a.TAR.ZST"), "a");
        assert_eq!(of("con.zip"), "解壓縮");
        assert_eq!(of(".zip"), "解壓縮");
        assert_eq!(of("a .zip"), "a");
    }
}
