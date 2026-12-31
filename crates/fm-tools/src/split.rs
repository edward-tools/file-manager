//! 分割與合併。分割片叫 `名稱.001`、`名稱.002`…，旁邊放 `名稱.sha256`。

use std::io::Read;
use std::path::{Path, PathBuf};

use fm_core::tools::{JoinPlan, ToolError, join_verified};
use sha2::{Digest, Sha256};

use crate::make::Made;
use crate::util::{self, Meter, Output};

/// 缺片時最多列出幾個名字（總數另外給）。
const LISTED: usize = 100;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 第 `n` 片的檔名。
pub fn part_name(name: &str, n: u32) -> String {
    format!("{name}.{n:03}")
}

pub use fm_core::tools::parse_part;

/// 分割時寫出來的檔案。
#[derive(Default)]
struct Written {
    /// 還是暫存名稱的。
    temps: Vec<PathBuf>,
    /// 已經改成正式名稱的，照改名的順序；第一個是 `.sha256`。
    named: Vec<PathBuf>,
}

impl Written {
    /// 收掉寫出來的東西；回傳清不掉（或刻意留下）的檔名。
    fn discard(self) -> Vec<String> {
        // 只有「本來就不在」才算清掉了；斷線時的「找不到路徑」不算。
        let remove = |path: &Path| match std::fs::remove_file(util::long_path(path)) {
            Ok(()) => true,
            Err(error) => error.raw_os_error() == Some(2),
        };
        let mut left = Vec::new();
        // 倒著刪到第一個 `.sha256`：有分割片刪不掉就留著它，合併時才知道缺片。
        for (index, path) in self.named.iter().enumerate().rev() {
            if (index == 0 && !left.is_empty()) || !remove(path) {
                left.push(util::name_of(path));
            }
        }
        for path in &self.temps {
            if !remove(path) {
                left.push(util::name_of(path));
            }
        }
        left
    }
}

/// 清不掉的檔案最多講幾個名字。
const SAID: usize = 10;

pub(crate) fn split(
    item: &Path,
    part_size: u64,
    meter: &mut Meter,
    made: &mut Made,
) -> Result<(), ToolError> {
    let mut written = Written::default();
    let result = write_set(item, part_size, meter, &mut written);
    let Err(error) = result else {
        // 最後一個結果是 `.sha256`。
        written.named.reverse();
        made.created.append(&mut written.named);
        return Ok(());
    };
    let left = written.discard();
    if left.is_empty() {
        return Err(error);
    }
    let mut said = fm_core::t!(tools::leftovers(
        left.len(),
        &left[..left.len().min(SAID)].join(fm_core::t!(core_tools::list_sep))
    ));
    if left.len() > SAID {
        said.push('…');
    }
    Err(match error {
        ToolError::Failed(why) => {
            let why = why.trim_end_matches(fm_core::t!(core_tools::period));
            ToolError::Failed(fm_core::t!(tools::error_then(why, &said)))
        }
        ToolError::Cancelled => {
            made.notes.push(said);
            ToolError::Cancelled
        }
    })
}

/// 現在分割 `item` 會多出哪些檔名（分割片與 `.sha256`）。
pub fn planned_names(item: &Path, part_size: u64) -> Result<Vec<String>, ToolError> {
    let original = util::name_of(item);
    let size = std::fs::metadata(item)
        .map_err(|e| util::failed(item, &e))?
        .len();
    if part_size == 0 || size <= part_size {
        return Err(ToolError::Failed(fm_core::t!(tools::no_need_to_split(
            &original
        ))));
    }
    let parts = size.div_ceil(part_size);
    if parts > u64::from(u32::MAX) {
        return Err(ToolError::Failed(fm_core::t!(tools::too_many_parts(
            &parts
        ))));
    }
    let name = free_name(item.parent().unwrap_or(item), &original, parts)?;
    Ok((1..=parts)
        .map(|n| part_name(&name, n as u32))
        .chain([format!("{name}.sha256")])
        .collect())
}

/// 全部先寫成暫存名稱，寫完、校驗值也算好了才改成正式名稱。
fn write_set(
    item: &Path,
    part_size: u64,
    meter: &mut Meter,
    written: &mut Written,
) -> Result<(), ToolError> {
    let dir = item.parent().unwrap_or(item);
    let original = util::name_of(item);
    let mut file = util::open(item).map_err(|e| util::failed(item, &e))?;
    let size = file.metadata().map_err(|e| util::failed(item, &e))?.len();
    if part_size == 0 || size <= part_size {
        return Err(ToolError::Failed(fm_core::t!(tools::no_need_to_split(
            &original
        ))));
    }
    let parts = size.div_ceil(part_size);
    // 片數是 32 位元的數字，再多記不下來。
    if parts > u64::from(u32::MAX) {
        return Err(ToolError::Failed(fm_core::t!(tools::too_many_parts(
            &parts
        ))));
    }

    meter.phase(fm_core::t!(tools::splitting), parts, size)?;
    let mut whole = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let write =
        |e: std::io::Error| ToolError::Failed(fm_core::t!(tools::cant_write(util::why(&e))));
    for part in 1..=parts {
        let mut output = Output::new(dir).map_err(write)?;
        written.temps.push(output.temp().to_path_buf());
        meter.on(&dir.join(part_name(&original, part as u32)))?;
        let mut left = part_size.min(size - (part - 1) * part_size);
        while left > 0 {
            let want = buffer.len().min(left as usize);
            let n = meter.read(&mut file, &mut buffer[..want], item)?;
            if n == 0 {
                return Err(ToolError::Failed(fm_core::t!(tools::got_shorter(
                    &original
                ))));
            }
            whole.update(&buffer[..n]);
            output.write(&buffer[..n]).map_err(write)?;
            left -= n as u64;
        }
        output.close().map_err(write)?;
        meter.progress.done = part;
    }

    let name = free_name(dir, &original, parts)?;
    let mut output = Output::new(dir).map_err(write)?;
    written.temps.push(output.temp().to_path_buf());
    // `#` 開頭的行 `sha256sum -c` 會略過。
    let line = format!(
        "# parts={parts} bytes={size}\n{} *{name}\n",
        hex(&whole.finalize())
    );
    output.write(line.as_bytes()).map_err(write)?;
    output.close().map_err(write)?;

    // `.sha256` 先改名，分割片從最後一片往前：改到一半停住時，一定看得出缺片。
    let targets = std::iter::once(dir.join(format!("{name}.sha256"))).chain(
        (1..=parts)
            .rev()
            .map(|n| dir.join(part_name(&name, n as u32))),
    );
    for target in targets {
        meter.on(&target)?;
        // i18n-ok: 不會發生的斷言
        let temp = written.temps.last().expect("每個名稱都有一個暫存檔");
        util::rename_new(temp, &target).map_err(|e| {
            ToolError::Failed(fm_core::t!(tools::cant_rename(
                &util::name_of(&target),
                &util::why(&e)
            )))
        })?;
        written.temps.pop();
        written.named.push(target);
    }
    Ok(())
}

/// 整組可以用的名稱：任何一個名稱被用掉就整組換編號，不蓋掉別的分割檔。
fn free_name(dir: &Path, original: &str, parts: u64) -> Result<String, ToolError> {
    // 資料夾只讀一次：片數很多時不用一片一片問。
    let taken: std::collections::HashSet<String> = util::entries(dir)
        .map_err(|e| util::failed(dir, &e))?
        .into_iter()
        .map(|(name, _)| name.to_string_lossy().to_lowercase())
        .collect();
    // 每一組現有分割片裡最小的編號。
    let mut lowest = std::collections::HashMap::new();
    for entry in &taken {
        if let Some((stem, n)) = parse_part(entry)
            && *entry == part_name(stem, n)
        {
            let low = lowest.entry(stem).or_insert(n);
            *low = n.min(*low);
        }
    }
    let mut number = 1;
    loop {
        let name = if number == 1 {
            original.to_owned()
        } else {
            fm_archive::names::numbered(original, false, number)
        };
        let lower = name.to_lowercase();
        if !taken.contains(&format!("{lower}.sha256"))
            && lowest
                .get(lower.as_str())
                .is_none_or(|&n| u64::from(n) > parts)
        {
            return Ok(name);
        }
        number += 1;
    }
}

struct Sum {
    sha256: String,
    parts: Option<u32>,
    bytes: Option<u64>,
}

/// `.sha256` 最多這麼大。
const SUM_LIMIT: u64 = 64 * 1024;

/// 最多讀到上限多一個位元組；超過、或不是文字就不用它。
fn small_text(file: impl Read) -> std::io::Result<Option<String>> {
    let mut bytes = Vec::new();
    file.take(SUM_LIMIT + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= SUM_LIMIT)
        .then(|| String::from_utf8(bytes).ok())
        .flatten())
}

/// 沒有這個檔、或內容不是這一組的：`None`。在那裡卻讀不到（權限、斷線）是錯誤。
fn read_sum(path: &Path, name: &str) -> Result<Option<Sum>, ToolError> {
    let unreadable = |e: std::io::Error| {
        ToolError::Failed(fm_core::t!(tools::cant_read(
            util::name_of(path),
            util::why(&e)
        )))
    };
    let meta = match util::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.raw_os_error() == Some(2) => return Ok(None),
        Err(e) => return Err(unreadable(e)),
    };
    // 只讀真的檔案：連結不跟過去（它可能指到允許的範圍外）。
    if !meta.is_file() {
        return Ok(None);
    }
    let Some(text) = util::open(path).and_then(small_text).map_err(unreadable)? else {
        return Ok(None);
    };
    let (mut sha256, mut parts, mut bytes) = (None, None, None);
    for line in text.trim_start_matches('\u{feff}').lines() {
        if let Some(comment) = line.strip_prefix('#') {
            for word in comment.split_whitespace() {
                if let Some(v) = word.strip_prefix("parts=") {
                    parts = v.parse().ok();
                } else if let Some(v) = word.strip_prefix("bytes=") {
                    bytes = v.parse().ok();
                }
            }
        } else if let Some((hash, file)) = line.split_once(' ') {
            let file = file.trim_start_matches([' ', '*']).trim_end();
            if hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
                && file.eq_ignore_ascii_case(name)
            {
                sha256 = Some(hash.to_ascii_lowercase());
            }
        }
    }
    // 別的檔案的校驗值不算數。
    Ok(sha256.map(|sha256| Sum {
        sha256,
        parts,
        bytes,
    }))
}

/// 任一片都可以，回傳整組的狀況。
pub fn plan(part: &Path) -> Result<JoinPlan, ToolError> {
    let dir = part.parent().unwrap_or(part);
    let file_name = util::name_of(part);
    let (name, _) = parse_part(&file_name)
        .ok_or_else(|| ToolError::Failed(fm_core::t!(tools::not_a_part(&file_name))))?;
    let lower = name.to_lowercase();
    let mut have = std::collections::BTreeMap::new();
    for (entry, meta) in util::entries(dir).map_err(|e| util::failed(dir, &e))? {
        let entry = entry.to_string_lossy().into_owned();
        if let Some((stem, n)) = parse_part(&entry)
            && stem.to_lowercase() == lower
            && entry.len() == part_name(stem, n).len()
            && let Ok(meta) = meta
            && meta.is_file()
        {
            have.insert(n, meta.len());
        }
    }
    let sum = read_sum(&dir.join(format!("{name}.sha256")), name)?;
    let last = have.keys().next_back().copied().unwrap_or(0);
    let parts = sum.as_ref().and_then(|s| s.parts).unwrap_or(last).max(1);
    // `.sha256` 寫的片數可能很大：缺幾片用算的，名字只列前面一些。
    let mut missing_total = parts - have.range(1..=parts).count() as u32;
    let mut missing: Vec<String> = (1..=parts)
        .filter(|n| !have.contains_key(n))
        .take(LISTED)
        .map(|n| part_name(name, n))
        .collect();
    let bytes: u64 = have.range(1..=parts).map(|(_, size)| size).sum();
    // 沒記片數時用總大小抓尾端少掉的片。
    if missing.is_empty()
        && let Some(expected) = sum.as_ref().and_then(|s| s.bytes)
        && expected > bytes
    {
        missing.push(part_name(name, parts.saturating_add(1)));
        missing_total = 1;
    }
    Ok(JoinPlan {
        first: dir.join(part_name(name, 1)),
        name: name.to_owned(),
        parts,
        bytes,
        missing,
        missing_total,
        sha256: sum.map(|s| s.sha256),
    })
}

pub(crate) fn join(first: &Path, meter: &mut Meter, made: &mut Made) -> Result<(), ToolError> {
    let plan = plan(first)?;
    if !plan.missing.is_empty() {
        return Err(ToolError::Failed(fm_core::t!(tools::missing_parts(
            &plan.missing.join(fm_core::t!(core_tools::list_sep))
        ))));
    }
    let dir: PathBuf = first.parent().unwrap_or(first).to_path_buf();
    let write =
        |e: std::io::Error| ToolError::Failed(fm_core::t!(tools::cant_write(util::why(&e))));
    meter.phase(
        fm_core::t!(tools::joining),
        u64::from(plan.parts),
        plan.bytes,
    )?;
    let mut output = Output::new(&dir).map_err(write)?;
    let mut whole = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    for n in 1..=plan.parts {
        let path = dir.join(part_name(&plan.name, n));
        meter.on(&path)?;
        let mut file = util::open(&path).map_err(|e| util::failed(&path, &e))?;
        loop {
            let got = meter.read(&mut file, &mut buffer, &path)?;
            if got == 0 {
                break;
            }
            whole.update(&buffer[..got]);
            output.write(&buffer[..got]).map_err(write)?;
        }
        meter.progress.done = u64::from(n);
    }
    let found = hex(&whole.finalize());
    match &plan.sha256 {
        Some(expected) if *expected != found => {
            // `output` 丟掉時刪掉暫存檔：錯的結果不留下來。
            return Err(ToolError::Failed(fm_core::t!(tools::hash_mismatch(
                &plan.name
            ))));
        }
        Some(_) => made
            .notes
            .push(fm_core::t!(core_tools::sentence(join_verified()))),
        None => made
            .notes
            .push(fm_core::t!(tools::not_verified(&plan.name))),
    }
    made.created.push(output.keep(&plan.name).map_err(write)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sum_file_is_read_only_up_to_the_limit() {
        // 沒有盡頭的來源也要停下來。
        assert!(small_text(std::io::repeat(b'a')).unwrap().is_none());
        assert_eq!(small_text(&b"abc"[..]).unwrap().as_deref(), Some("abc"));
    }
}
