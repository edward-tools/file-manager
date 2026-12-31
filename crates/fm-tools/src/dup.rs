//! 找重複檔案：先比大小，再比頭尾，最後比整個內容（SHA-256）。

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use fm_core::tools::{DupFile, DupGroup, DupReport, LargestReport, Skipped, ToolError};
use sha2::{Digest, Sha256};

use crate::util::{self, Meter, Tick};

/// 第二關各讀開頭與結尾這麼多。
const EDGE: u64 = 16 * 1024;

type Hash = [u8; 32];

/// 為什麼沒算進去。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Skip {
    Link,
    Cloud,
    Unreadable,
}

/// `roots` 可以是資料夾或檔案。
pub fn find(roots: &[PathBuf], tick: &mut Tick) -> Result<DupReport, ToolError> {
    let mut meter = Meter::new(tick);
    let mut report = DupReport::default();
    let files = {
        let mut files = Vec::new();
        let skipped = &mut report.skipped;
        collect(roots, &mut |_, s| skipped.push(s), &mut meter, &mut |f| {
            files.push(f)
        })?;
        files
    };
    report.scanned = files.len() as u64;

    let mut by_size: HashMap<u64, Vec<DupFile>> = HashMap::new();
    for file in files {
        by_size.entry(file.size).or_default().push(file);
    }
    by_size.retain(|_, group| group.len() > 1);

    // 同大小裡的硬連結只留一個。
    let total: u64 = by_size.values().map(|g| g.len() as u64).sum();
    meter.phase(fm_core::t!(tools::matching_ends), total, 0)?;
    let mut by_edge: HashMap<(u64, Hash), Vec<DupFile>> = HashMap::new();
    for (size, mut group) in by_size {
        group.sort_by(|a, b| a.path.cmp(&b.path));
        let mut seen = HashSet::new();
        for file in group {
            meter.on(&file.path)?;
            meter.progress.done += 1;
            match edges(&file) {
                Ok((identity, hash)) => {
                    if identity.is_some_and(|id| !seen.insert(id)) {
                        report.hard_links += 1;
                        continue;
                    }
                    by_edge.entry((size, hash)).or_default().push(file);
                }
                Err(e) => report.skipped.push(Skipped {
                    path: file.path,
                    why: util::why(&e),
                }),
            }
        }
    }
    by_edge.retain(|_, group| group.len() > 1);

    let (count, bytes) = by_edge.iter().fold((0, 0), |(n, b), ((size, _), g)| {
        (n + g.len() as u64, b + size * g.len() as u64)
    });
    meter.phase(fm_core::t!(tools::matching_full), count, bytes)?;
    let mut by_content: HashMap<(u64, Hash), Vec<DupFile>> = HashMap::new();
    for ((size, edge), group) in by_edge {
        for file in group {
            meter.on(&file.path)?;
            meter.progress.done += 1;
            // 頭尾兩段已經涵蓋整個檔案就不用再讀。
            if size <= 2 * EDGE {
                meter.progress.bytes_done += size;
                by_content.entry((size, edge)).or_default().push(file);
                continue;
            }
            match whole(&file.path, &mut meter) {
                Ok(hash) => by_content.entry((size, hash)).or_default().push(file),
                Err(ToolError::Cancelled) => return Err(ToolError::Cancelled),
                Err(ToolError::Failed(why)) => report.skipped.push(Skipped {
                    path: file.path,
                    why,
                }),
            }
        }
    }

    report.groups = by_content
        .into_iter()
        .filter(|(_, files)| files.len() > 1)
        .map(|((size, _), mut files)| {
            files.sort_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
            DupGroup { size, files }
        })
        .collect();
    report.groups.sort_by(|a, b| {
        let waste = |g: &DupGroup| g.size * (g.files.len() as u64 - 1);
        waste(b)
            .cmp(&waste(a))
            .then_with(|| a.files[0].path.cmp(&b.files[0].path))
    });
    report.skipped.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(report)
}

/// 走過 `roots` 底下的每個檔案交給 `found`；看不到的記在 `skipped`。
pub(crate) fn collect(
    roots: &[PathBuf],
    skipped: &mut dyn FnMut(Skip, Skipped),
    meter: &mut Meter,
    found: &mut dyn FnMut(DupFile),
) -> Result<(), ToolError> {
    meter.phase(fm_core::t!(tools::finding), 0, 0)?;
    // 選了資料夾又選了它裡面的東西時不重複算。
    let mut seen: HashSet<String> = HashSet::new();
    let mut stack = Vec::new();
    for root in roots {
        match util::metadata(root) {
            Ok(meta) => stack.push((root.clone(), meta)),
            Err(e) => skipped(
                Skip::Unreadable,
                Skipped {
                    path: root.clone(),
                    why: util::why(&e),
                },
            ),
        }
    }
    while let Some((path, meta)) = stack.pop() {
        meter.on(&path)?;
        // 只有一個起點時不會走到兩次，不必記。
        if roots.len() > 1 && !seen.insert(path.to_string_lossy().to_lowercase()) {
            continue;
        }
        let skip = |why: &str| Skipped {
            path: path.clone(),
            why: why.into(),
        };
        if util::is_link(&meta) {
            skipped(Skip::Link, skip(fm_core::t!(tools::link_skipped)));
        } else if meta.is_dir() {
            match util::entries(&path) {
                Ok(entries) => {
                    for (name, meta) in entries {
                        let child = path.join(name);
                        match meta {
                            Ok(meta) => stack.push((child, meta)),
                            Err(e) => skipped(
                                Skip::Unreadable,
                                Skipped {
                                    path: child,
                                    why: util::why(&e),
                                },
                            ),
                        }
                    }
                }
                Err(e) => skipped(Skip::Unreadable, skip(&util::why(&e))),
            }
        } else if util::cloud_only(&meta) {
            skipped(Skip::Cloud, skip(fm_core::t!(tools::cloud_only)));
        } else {
            meter.progress.done += 1;
            found(DupFile {
                size: meta.len(),
                modified: meta.modified().ok(),
                path,
            });
        }
    }
    Ok(())
}

/// 最大的 `limit` 個檔案。
pub fn largest(
    roots: &[PathBuf],
    limit: usize,
    tick: &mut Tick,
) -> Result<LargestReport, ToolError> {
    let mut report = LargestReport::default();
    let mut meter = Meter::new(tick);
    let mut files: Vec<DupFile> = Vec::new();
    let order = |a: &DupFile, b: &DupFile| (b.size, &a.path).cmp(&(a.size, &b.path));
    let mut scanned = 0;
    let skipped = &mut report.skipped;
    collect(
        roots,
        &mut |_, s| skipped.push(s),
        &mut meter,
        &mut |file| {
            scanned += 1;
            files.push(file);
            // 整顆磁碟有幾百萬個檔案：只留有機會上榜的。
            if files.len() >= limit.saturating_mul(2).max(1) {
                files.sort_unstable_by(order);
                files.truncate(limit);
            }
        },
    )?;
    files.sort_unstable_by(order);
    files.truncate(limit);
    report.files = files;
    report.scanned = scanned;
    report.skipped.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(report)
}

fn edges(file: &DupFile) -> std::io::Result<(Option<(u32, u64)>, Hash)> {
    let mut handle = util::open(&file.path)?;
    let identity = util::identity(&handle);
    let mut hash = Sha256::new();
    let mut buffer = Vec::new();
    (&mut handle).take(EDGE).read_to_end(&mut buffer)?;
    if file.size > EDGE {
        handle.seek(SeekFrom::Start(file.size.saturating_sub(EDGE).max(EDGE)))?;
        (&mut handle).take(EDGE).read_to_end(&mut buffer)?;
    }
    hash.update(&buffer);
    Ok((identity, hash.finalize().into()))
}

fn whole(path: &Path, meter: &mut Meter) -> Result<Hash, ToolError> {
    let mut file = util::open(path).map_err(|e| ToolError::Failed(util::why(&e)))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        meter.check()?;
        let n = file
            .read(&mut buffer)
            .map_err(|e| ToolError::Failed(util::why(&e)))?;
        if n == 0 {
            return Ok(hash.finalize().into());
        }
        meter.progress.bytes_done += n as u64;
        hash.update(&buffer[..n]);
    }
}

/// 掃描之後大小或時間變了、或不見了的。
pub fn changed(files: &[DupFile]) -> Vec<PathBuf> {
    files
        .iter()
        .filter(|file| {
            !util::metadata(&file.path)
                .is_ok_and(|meta| meta.len() == file.size && meta.modified().ok() == file.modified)
        })
        .map(|file| file.path.clone())
        .collect()
}
