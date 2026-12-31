//! 別的程式拖進來、或放在剪貼簿裡的內容（`IDataObject`）。
//!
//! 檔案清單（`CF_HDROP`）直接用原來的路徑。還不是檔案的（`FileGroupDescriptorW`＋
//! `FileContents`，郵件附件就是這種），以及放在暫存資料夾、放下後來源可能就刪掉的，
//! 先寫進自己的暫存資料夾，再交給一般的複製流程（同名會問、可復原）。
//! 寫到一半失敗就整個清掉，不留半個檔。

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use fm_core::api::{ErrorKind, FmError};
use fm_core::external::Incoming;
use windows::Win32::Globalization::{CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::Win32::System::Com::StructuredStorage::StgCreateDocfile;
use windows::Win32::System::Com::{
    DVASPECT_CONTENT, FORMATETC, IDataObject, IStream, STGC_DEFAULT, STGM_CREATE,
    STGM_SHARE_EXCLUSIVE, STGM_WRITE, STGMEDIUM, TYMED_HGLOBAL, TYMED_ISTORAGE, TYMED_ISTREAM,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{PCWSTR, w};

use super::{Shared, arrive, check, journal, names, origin};
use crate::error;

/// 還沒交還的暫存資料夾：（紀錄裡的編號，暫存項目）。
pub(super) type Stagings = Mutex<HashMap<PathBuf, (u64, journal::Temp)>>;

const FD_ATTRIBUTES: u32 = 0x4;
const FD_WRITESTIME: u32 = 0x20;
const FD_FILESIZE: u32 = 0x40;
const DIRECTORY: u32 = 0x10;

fn failed(e: &windows::core::Error) -> FmError {
    error::from_windows(e)
}

pub(super) fn unreadable(why: &str) -> FmError {
    error::new(ErrorKind::Other, fm_core::t!(win::drop::unreadable(&why)))
}

fn descriptor_format(wide: bool) -> u16 {
    let name = if wide {
        w!("FileGroupDescriptorW")
    } else {
        w!("FileGroupDescriptor")
    };
    // SAFETY: 固定的 0 結尾字串。
    unsafe { RegisterClipboardFormatW(name) as u16 }
}

fn contents_format() -> u16 {
    // SAFETY: 固定的 0 結尾字串。
    unsafe { RegisterClipboardFormatW(w!("FileContents")) as u16 }
}

fn wanted(format: u16, index: i32, tymed: u32) -> FORMATETC {
    FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: index,
        tymed,
    }
}

/// 拿到的一份資料；丟掉時照系統的規則釋放。
struct Medium(STGMEDIUM);

impl Drop for Medium {
    fn drop(&mut self) {
        // SAFETY: GetData 給的那一份，只釋放一次。
        unsafe { ReleaseStgMedium(&mut self.0) };
    }
}

impl Medium {
    fn get(data: &IDataObject, format: FORMATETC) -> Result<Self, FmError> {
        // SAFETY: format 在呼叫期間有效。
        unsafe { data.GetData(&format) }
            .map(Self)
            .map_err(|e| failed(&e))
    }

    fn is(&self, tymed: i32) -> bool {
        self.0.tymed == tymed as u32
    }

    /// `HGLOBAL` 裡的位元組。
    fn bytes(&self) -> Result<Vec<u8>, FmError> {
        if !self.is(TYMED_HGLOBAL.0) {
            return Err(unreadable(fm_core::t!(win::drop::bad_format)));
        }
        // SAFETY: tymed 是 HGLOBAL；鎖住期間照它回報的大小讀。
        unsafe {
            let memory = self.0.u.hGlobal;
            let size = GlobalSize(memory);
            let at = GlobalLock(memory);
            if at.is_null() {
                return Err(unreadable(fm_core::t!(win::drop::no_memory)));
            }
            let out = std::slice::from_raw_parts(at.cast::<u8>(), size).to_vec();
            let _ = GlobalUnlock(memory);
            Ok(out)
        }
    }
}

fn has(data: &IDataObject, format: u16, tymed: u32) -> bool {
    let format = wanted(format, -1, tymed);
    // SAFETY: format 在呼叫期間有效。
    unsafe { data.QueryGetData(&format) }.is_ok()
}

/// 清單裡的一項。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Described {
    /// 相對路徑的每一段，已經改成 Windows 能用的名稱。
    pub(super) name: Vec<OsString>,
    /// 改名前的每一段（小寫）：改完撞名的兩個資料夾不可以併在一起。
    key: Vec<String>,
    pub(super) folder: bool,
    size: Option<u64>,
    modified: Option<SystemTime>,
}

fn number(bytes: &[u8], at: usize) -> u32 {
    // i18n-ok: 不會發生的斷言
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("長度剛核對過"))
}

fn file_time(ticks: u64) -> Option<SystemTime> {
    // 1601 到 1970 的秒數。
    const EPOCH: u64 = 11_644_473_600;
    let since = Duration::from_nanos(ticks.checked_mul(100)?);
    since
        .checked_sub(Duration::from_secs(EPOCH))
        .and_then(|d| SystemTime::UNIX_EPOCH.checked_add(d))
}

fn ansi(bytes: &[u8]) -> Vec<u16> {
    // SAFETY: 先問長度，再寫進剛好那麼長的緩衝區。
    unsafe {
        let length = MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, None);
        let mut out = vec![0u16; length.max(0) as usize];
        MultiByteToWideChar(
            CP_ACP,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut out),
        );
        out
    }
}

/// 結尾的點與空白拿掉（Windows 會自己丟掉，名字就對不上了）。
fn trimmed(name: &OsStr) -> OsString {
    let mut units: Vec<u16> = name.encode_wide().collect();
    while matches!(units.last(), Some(&c) if c == u16::from(b'.') || c == u16::from(b' ')) {
        units.pop();
    }
    OsString::from_wide(&units)
}

/// 一段名稱改成 Windows 能用的：改完再驗一次長度、保留名稱與結尾。
fn safe_part(part: &[u16]) -> OsString {
    let units: Vec<u16> = part
        .iter()
        .map(|&c| match c {
            0..=31 => u16::from(b'_'),
            c if r#"<>:"|?*"#.encode_utf16().any(|bad| bad == c) => u16::from(b'_'),
            c => c,
        })
        .collect();
    let cut = |name: &OsStr| trimmed(&names::fit(&trimmed(name)));
    let mut name = cut(&OsString::from_wide(&units));
    if name.is_empty() || names::check(&name).is_err() {
        let mut prefixed = OsString::from("_");
        prefixed.push(&name);
        name = cut(&prefixed);
    }
    match names::check(&name) {
        Ok(()) => name,
        Err(_) => fm_core::t!(win::drop::attachment).into(),
    }
}

/// 對方給的名稱變成可以用的相對路徑；往上跳的整個不收。
/// 回傳（能用的每一段，原本的每一段）。
fn safe_name(raw: &[u16]) -> Result<(Vec<OsString>, Vec<String>), FmError> {
    let mut parts = Vec::new();
    let mut key = Vec::new();
    for part in raw.split(|&c| c == u16::from(b'\\') || c == u16::from(b'/')) {
        if part.is_empty() || part == [u16::from(b'.')] {
            continue;
        }
        if part == [u16::from(b'.'), u16::from(b'.')] {
            return Err(unreadable(fm_core::t!(win::drop::escaping_name)));
        }
        parts.push(safe_part(part));
        key.push(String::from_utf16_lossy(part).to_lowercase());
    }
    if parts.is_empty() {
        parts.push(fm_core::t!(win::drop::attachment).into());
        key.push(fm_core::t!(win::drop::attachment).into());
    }
    Ok((parts, key))
}

/// `FILEGROUPDESCRIPTORW`（或 ANSI 版）：數量後面接固定大小的每一筆。
pub(super) fn parse(bytes: &[u8], wide: bool) -> Result<Vec<Described>, FmError> {
    let record = 72 + if wide { 520 } else { 260 };
    let short = || unreadable(fm_core::t!(win::drop::short_list));
    if bytes.len() < 4 {
        return Err(short());
    }
    let count = number(bytes, 0) as usize;
    let needed = count.checked_mul(record).ok_or_else(short)?;
    let body = bytes
        .get(4..)
        .filter(|b| b.len() >= needed)
        .ok_or_else(short)?;
    body.chunks_exact(record)
        .take(count)
        .map(|item| {
            let flags = number(item, 0);
            let raw = &item[72..];
            let name: Vec<u16> = if wide {
                raw.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&c| u16::from_le_bytes(c))
                    .take_while(|&c| c != 0)
                    .collect()
            } else {
                let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
                ansi(&raw[..end])
            };
            let pair = |high: usize, low: usize| {
                u64::from(number(item, high)) << 32 | u64::from(number(item, low))
            };
            let (name, key) = safe_name(&name)?;
            Ok(Described {
                name,
                key,
                folder: flags & FD_ATTRIBUTES != 0 && number(item, 36) & DIRECTORY != 0,
                size: (flags & FD_FILESIZE != 0).then(|| pair(64, 68)),
                modified: (flags & FD_WRITESTIME != 0)
                    .then(|| file_time(pair(60, 56)))
                    .flatten(),
            })
        })
        .collect()
}

/// 還不是檔案的內容有幾項；沒有這種內容是 `None`。
pub(super) fn described(data: &IDataObject) -> Option<Result<Vec<Described>, FmError>> {
    let hglobal = TYMED_HGLOBAL.0 as u32;
    let wide = [true, false]
        .into_iter()
        .find(|&wide| has(data, descriptor_format(wide), hglobal))?;
    let format = wanted(descriptor_format(wide), -1, hglobal);
    Some(
        Medium::get(data, format)
            .and_then(|medium| medium.bytes())
            .and_then(|bytes| parse(&bytes, wide)),
    )
}

/// 瀏覽器拖過來的連結：沒有真的檔案、有網址格式。圖片之類帶著內容的不算
/// （虛擬檔案最多一個 `.url` 捷徑），照原本收檔案的做法。
pub(super) fn link(data: &IDataObject) -> Option<String> {
    let hglobal = TYMED_HGLOBAL.0 as u32;
    if !dropped_paths(data).is_empty() {
        return None;
    }
    if let Some(items) = described(data) {
        let items = items.ok()?;
        let shortcut = |d: &Described| {
            let name = d.name.last().map(|n| n.to_string_lossy().to_lowercase());
            name.is_some_and(|n| n.ends_with(".url"))
        };
        if items.len() > 1 || !items.iter().all(shortcut) {
            return None;
        }
    }
    // SAFETY: 固定的 0 結尾字串。
    let format = unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) } as u16;
    let bytes = has(data, format, hglobal)
        .then(|| Medium::get(data, wanted(format, -1, hglobal)).and_then(|m| m.bytes()))?
        .ok()?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .take_while(|&c| c != 0)
        .collect();
    let url = String::from_utf16(&units).ok()?;
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")).then_some(url)
}

/// `CF_HDROP` 的路徑；沒有是空的。
pub(super) fn dropped_paths(data: &IDataObject) -> Vec<PathBuf> {
    let format = wanted(CF_HDROP.0, -1, TYMED_HGLOBAL.0 as u32);
    let Ok(medium) = Medium::get(data, format) else {
        return Vec::new();
    };
    if !medium.is(TYMED_HGLOBAL.0) {
        return Vec::new();
    }
    // SAFETY: tymed 是 HGLOBAL，內容是 DROPFILES；medium 活著期間有效。
    let drop = HDROP(unsafe { medium.0.u.hGlobal }.0);
    // SAFETY: 索引 -1 查數量。
    let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
    (0..count)
        .map(|index| {
            // SAFETY: 先查長度再讀。
            let length = unsafe { DragQueryFileW(drop, index, None) } as usize;
            let mut buffer = vec![0u16; length + 1];
            // SAFETY: buffer 長度由切片帶入。
            let read = unsafe { DragQueryFileW(drop, index, Some(&mut buffer)) } as usize;
            PathBuf::from(OsString::from_wide(&buffer[..read]))
        })
        .collect()
}

/// 放在暫存資料夾裡的（壓縮程式拖出來的就是這樣），放下之後可能就被刪掉。
pub(super) fn temporary(paths: &[PathBuf], temp: &Path) -> bool {
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    let temp = lower(temp);
    let temp = temp.trim_end_matches('\\');
    paths.iter().any(|p| {
        lower(p)
            .strip_prefix(temp)
            .is_some_and(|rest| rest.starts_with('\\'))
    })
}

/// 這一層還沒有的名稱。
pub(super) fn free(folder: &Path, name: &OsStr, directory: bool) -> PathBuf {
    let mut at = folder.join(name);
    let mut n = 2;
    while at.symlink_metadata().is_ok() {
        at = folder.join(names::numbered(name, directory, n));
        n += 1;
    }
    at
}

/// 一項的內容寫進 `to`（還不存在）。
fn write_contents(
    data: &IDataObject,
    index: usize,
    item: &Described,
    to: &Path,
    report: &mut arrive::Report,
) -> Result<(), FmError> {
    let tymed = (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0 | TYMED_ISTORAGE.0) as u32;
    let medium = Medium::get(data, wanted(contents_format(), index as i32, tymed))?;
    let io_failed = |e: io::Error| error::from_io(&e);
    if medium.is(TYMED_ISTORAGE.0) {
        // 郵件本身（.msg）是一個複合文件。
        // SAFETY: tymed 是 IStorage。
        let source = unsafe { medium.0.u.pstg.as_ref() }
            .cloned()
            .ok_or_else(|| unreadable(fm_core::t!(win::drop::empty)))?;
        let path: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: path 以 0 結尾、呼叫期間有效；目標是剛建立的那一個。
        unsafe {
            let mode = STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE;
            let target =
                StgCreateDocfile(PCWSTR(path.as_ptr()), mode, None).map_err(|e| failed(&e))?;
            source.CopyTo(None, None, &target).map_err(|e| failed(&e))?;
            target
                .Commit(STGC_DEFAULT.0 as u32)
                .map_err(|e| failed(&e))?;
        }
        return Ok(());
    }
    let room = to.parent().and_then(check::free_space);
    let mut file = File::create_new(to).map_err(io_failed)?;
    if medium.is(TYMED_ISTREAM.0) {
        // SAFETY: tymed 是 IStream。
        let stream: IStream = unsafe { medium.0.u.pstm.as_ref() }
            .cloned()
            .ok_or_else(|| unreadable(fm_core::t!(win::drop::empty)))?;
        let mut buffer = vec![0u8; 256 * 1024];
        let mut total = 0u64;
        loop {
            let mut read = 0u32;
            // SAFETY: 最多寫 buffer.len() 個位元組，實際寫多少放在 read。
            unsafe {
                stream.Read(
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    Some(&mut read),
                )
            }
            .ok()
            .map_err(|e| failed(&e))?;
            if read == 0 {
                break;
            }
            total += u64::from(read);
            fits(total, room)?;
            report.add(u64::from(read))?;
            file.write_all(&buffer[..read as usize])
                .map_err(io_failed)?;
        }
        if item.size.is_some_and(|size| total < size) {
            return Err(unreadable(fm_core::t!(win::drop::incomplete)));
        }
    } else {
        let bytes = medium.bytes()?;
        // 記憶體區塊可能比檔案大。
        let length = item.size.unwrap_or(bytes.len() as u64);
        let length = usize::try_from(length)
            .ok()
            .filter(|&n| n <= bytes.len())
            .ok_or_else(|| unreadable(fm_core::t!(win::drop::incomplete)))?;
        for part in bytes[..length].chunks(256 * 1024) {
            report.add(part.len() as u64)?;
            file.write_all(part).map_err(io_failed)?;
        }
    }
    if let Some(modified) = item.modified {
        // 時間設不上去不算失敗。
        let _ = file.set_modified(modified);
    }
    Ok(())
}

/// 來源可能一直給下去（宣稱的大小不能信）：超過磁碟剩下的空間就停。
fn fits(total: u64, room: Option<u64>) -> Result<(), FmError> {
    match room {
        Some(room) if total > room => Err(error::new(
            ErrorKind::NoSpace,
            fm_core::t!(win::drop::too_big),
        )),
        _ => Ok(()),
    }
}

/// `parts` 這一層層資料夾在暫存資料夾裡的位置；沒有就建。
/// 同一個原名用同一個，改名後撞到別人的另外取名。
fn folder_for(
    made: &mut HashMap<Vec<String>, PathBuf>,
    into: &Path,
    parts: &[OsString],
    key: &[String],
) -> Result<PathBuf, FmError> {
    let mut folder = into.to_path_buf();
    for (depth, part) in parts.iter().enumerate() {
        let key = &key[..=depth];
        folder = match made.get(key) {
            Some(found) => found.clone(),
            None => {
                let at = free(&folder, part, true);
                fs::create_dir(&at).map_err(|e| error::from_io(&e))?;
                made.insert(key.to_vec(), at.clone());
                at
            }
        };
    }
    Ok(folder)
}

/// 清單上的每一項寫進 `into`，回傳最上層的那些。
pub(super) fn write_all(
    data: &IDataObject,
    items: &[Described],
    into: &Path,
    report: &mut arrive::Report,
) -> Result<Vec<PathBuf>, FmError> {
    let mut top = Vec::new();
    let mut made = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        // i18n-ok: 不會發生的斷言
        let (leaf, parents) = item.name.split_last().expect("至少一段");
        let at = if item.folder {
            folder_for(&mut made, into, &item.name, &item.key)?
        } else {
            let folder = folder_for(&mut made, into, parents, &item.key)?;
            let at = free(&folder, leaf, false);
            report.start(&at)?;
            write_contents(data, index, item, &at, report)?;
            report.done();
            at
        };
        let first = match item.name.len() {
            1 => at,
            _ => made[&item.key[..1]].clone(),
        };
        if !top.contains(&first) {
            top.push(first);
        }
    }
    Ok(top)
}

/// 建一個暫存資料夾，並記在操作紀錄裡：中途當掉的話下次啟動清掉。
fn new_staging(shared: &Shared) -> Result<(PathBuf, u64, journal::Temp), FmError> {
    // i18n-ok: 安靜的紀錄，不顯示
    let op = shared.journal.begin_quiet("接收拖放的內容")?;
    let name = fm_archive::staging::folder_name(&fm_archive::staging::token());
    let dir = std::env::temp_dir().join(name);
    fs::create_dir(&dir).map_err(|e| error::from_io(&e))?;
    let temp = shared.journal.temp(op, &dir)?;
    Ok((dir, op, temp))
}

/// 在暫存資料夾裡做 `fill`；失敗就整個清掉。
pub(super) fn staged(
    shared: &Shared,
    fill: impl FnOnce(&Path) -> Result<Vec<PathBuf>, FmError>,
) -> Result<Incoming, FmError> {
    let (dir, op, temp) = new_staging(shared)?;
    match fill(&dir) {
        Ok(paths) => {
            let mut kept = shared
                .stagings
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            kept.insert(dir.clone(), (op, temp));
            Ok(Incoming {
                paths,
                staging: Some(dir),
                sequence: 0,
            })
        }
        Err(failure) => {
            if temp.clear().is_ok() {
                let _ = shared.journal.end(op);
            }
            Err(failure)
        }
    }
}

/// 暫存資料夾用完了。
pub(super) fn discard(shared: &Shared, dir: &Path) {
    origin::forget(shared, dir);
    let found = shared
        .stagings
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(dir);
    if let Some((op, temp)) = found
        && temp.clear().is_ok()
    {
        let _ = shared.journal.end(op);
    }
}

/// 檔案幾個、總共多大（有一個沒說大小就是 0＝不知道）。
pub(super) fn totals(items: &[Described]) -> (usize, u64) {
    let files = items.iter().filter(|i| !i.folder);
    let bytes: Option<u64> = files.clone().map(|i| i.size).sum();
    (files.count(), bytes.unwrap_or(0))
}

/// 當場把放下（或貼上）的內容拿進來：現成的檔案給路徑，其他的寫進暫存資料夾。
pub(super) fn receive(shared: &Shared, data: &IDataObject) -> Result<Incoming, FmError> {
    // 兩種都有時用檔案清單：那是現成的檔案。
    let paths = dropped_paths(data);
    if !paths.is_empty() {
        return Ok(Incoming {
            paths,
            staging: None,
            sequence: 0,
        });
    }
    let items = described(data).ok_or_else(|| unreadable(fm_core::t!(win::drop::no_files)))??;
    let mut report = arrive::Report::silent();
    staged(shared, |dir| write_all(data, &items, dir, &mut report))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &str, flags: u32, attributes: u32, size: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; 592];
        bytes[..4].copy_from_slice(&flags.to_le_bytes());
        bytes[36..40].copy_from_slice(&attributes.to_le_bytes());
        bytes[68..72].copy_from_slice(&size.to_le_bytes());
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        bytes[72..72 + units.len()].copy_from_slice(&units);
        bytes
    }

    fn group(records: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = (records.len() as u32).to_le_bytes().to_vec();
        records.iter().for_each(|r| bytes.extend(r));
        bytes
    }

    #[test]
    fn descriptors_are_read_with_their_sizes_and_folders() {
        let bytes = group(&[
            record("報告.pdf", FD_FILESIZE, 0, 12),
            record("夾", FD_ATTRIBUTES, DIRECTORY, 0),
            record(r"夾\內.txt", 0, 0, 0),
        ]);
        let items = parse(&bytes, true).unwrap();
        assert_eq!(items[0].name, ["報告.pdf"]);
        assert_eq!(items[0].size, Some(12));
        assert!(items[1].folder && !items[0].folder);
        assert_eq!(items[2].name, ["夾", "內.txt"]);
        assert!(parse(&bytes[..100], true).is_err());
    }

    #[test]
    fn names_cannot_climb_out_or_use_bad_characters() {
        let bad = group(&[record(r"..\外面.txt", 0, 0, 0)]);
        assert!(parse(&bad, true).is_err());
        let odd = group(&[
            record(r"C:\a<b>.txt", 0, 0, 0),
            record("CON", 0, 0, 0),
            record("尾巴. ", 0, 0, 0),
        ]);
        let items = parse(&odd, true).unwrap();
        assert_eq!(items[0].name, ["C_", "a_b_.txt"]);
        assert_eq!(items[1].name, ["_CON"]);
        assert_eq!(items[2].name, ["尾巴"]);
    }

    #[test]
    fn names_are_checked_again_after_they_are_changed() {
        let long = "長".repeat(251);
        let odd = group(&[
            // 改字元、加底線之後超過長度上限的。
            record(&format!("{long}.txt   "), 0, 0, 0),
            record(&format!("CON.{}", "x".repeat(250)), 0, 0, 0),
            record(".. ", 0, 0, 0),
            record(r"\\server\share\a", 0, 0, 0),
        ]);
        let items = parse(&odd, true).unwrap();
        for item in &items {
            for part in &item.name {
                assert!(names::check(part).is_ok(), "{part:?}");
            }
        }
        assert!(items[0].name[0].to_string_lossy().ends_with(".txt"));
        assert_eq!(items[0].name[0].encode_wide().count(), 255);
        assert_eq!(items[2].name, ["_"]);
        assert_eq!(items[3].name, ["server", "share", "a"]);
    }

    #[test]
    fn more_than_the_disk_can_hold_is_refused() {
        assert!(fits(10, Some(10)).is_ok());
        assert!(fits(10, None).is_ok());
        assert_eq!(fits(11, Some(10)).unwrap_err().kind, ErrorKind::NoSpace);
    }

    #[test]
    fn only_things_inside_the_temp_folder_count_as_temporary() {
        let temp = Path::new(r"C:\Users\a\AppData\Local\Temp\");
        let inside = [PathBuf::from(r"c:\users\a\appdata\local\temp\7z\a.txt")];
        let beside = [PathBuf::from(r"C:\Users\a\AppData\Local\Temporary\a.txt")];
        assert!(temporary(&inside, temp));
        assert!(!temporary(&beside, temp));
    }
}
