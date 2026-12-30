//! 比較兩個資料夾。

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::Metadata;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fm_core::tools::{CompareKind, CompareMeta, CompareReport, CompareRow, Skipped, ToolError};

use crate::util::{self, Meter, Tick};

/// 時間差在這以內算相同（FAT 與網路磁碟只記到 2 秒）。
const SLACK: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Pair {
    left: Option<(OsString, Metadata)>,
    right: Option<(OsString, Metadata)>,
}

fn meta_of(meta: &Metadata) -> CompareMeta {
    CompareMeta {
        is_dir: meta.is_dir(),
        size: if meta.is_dir() { 0 } else { meta.len() },
        modified: meta.modified().ok(),
    }
}

/// 兩邊的內容按名稱（不分大小寫）配對。任一邊讀不到就整層不列，免得把讀不到的當成「只在另一邊」。
pub fn folders(
    left: &Path,
    right: &Path,
    by_content: bool,
    tick: &mut Tick,
) -> Result<CompareReport, ToolError> {
    let mut meter = Meter::new(tick);
    meter.phase(fm_core::t!(tools::comparing_folders), 0, 0)?;
    let mut report = CompareReport {
        left: left.to_path_buf(),
        right: right.to_path_buf(),
        by_content,
        ..Default::default()
    };
    for root in [left, right] {
        util::entries(root).map_err(|e| {
            ToolError::Failed(fm_core::t!(tools::cant_read(
                &root.display(),
                &util::why(&e)
            )))
        })?;
    }
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let mut pairs: BTreeMap<String, Pair> = BTreeMap::new();
        let mut readable = true;
        for (root, is_left) in [(left, true), (right, false)] {
            let dir = if relative.as_os_str().is_empty() {
                root.to_path_buf()
            } else {
                root.join(&relative)
            };
            match util::entries(&dir) {
                Ok(entries) => {
                    for (name, meta) in entries {
                        match meta {
                            Ok(meta) => {
                                let pair = pairs
                                    .entry(name.to_string_lossy().to_lowercase())
                                    .or_default();
                                let side = if is_left {
                                    &mut pair.left
                                } else {
                                    &mut pair.right
                                };
                                *side = Some((name, meta));
                            }
                            Err(e) => {
                                report.skipped.push(Skipped {
                                    path: dir.join(&name),
                                    why: util::why(&e),
                                });
                                readable = false;
                            }
                        }
                    }
                }
                Err(e) => {
                    report.skipped.push(Skipped {
                        path: dir,
                        why: util::why(&e),
                    });
                    readable = false;
                }
            }
        }
        if !readable {
            continue;
        }
        for pair in pairs.into_values() {
            let name = pair
                .left
                .as_ref()
                .or(pair.right.as_ref())
                .map(|(name, _)| name.clone())
                .unwrap_or_default();
            let path = relative.join(name);
            meter.on(&path)?;
            meter.progress.done += 1;
            let left_meta = pair.left.as_ref().map(|(_, m)| meta_of(m));
            let right_meta = pair.right.as_ref().map(|(_, m)| meta_of(m));
            let kind = match (&pair.left, &pair.right) {
                (Some(_), None) => CompareKind::LeftOnly,
                (None, Some(_)) => CompareKind::RightOnly,
                (Some((_, a)), Some((_, b))) => {
                    if util::is_link(a) || util::is_link(b) {
                        report.skipped.push(Skipped {
                            path: left.join(&path),
                            why: fm_core::t!(tools::link_not_followed).into(),
                        });
                        continue;
                    }
                    if a.is_dir() && b.is_dir() {
                        pending.push(path);
                        continue;
                    }
                    if a.is_dir() != b.is_dir() || a.len() != b.len() {
                        CompareKind::Different
                    } else if by_content {
                        if util::cloud_only(a) || util::cloud_only(b) {
                            report.skipped.push(Skipped {
                                path: left.join(&path),
                                why: fm_core::t!(tools::cloud_only).into(),
                            });
                            continue;
                        }
                        match same_content(&left.join(&path), &right.join(&path), &mut meter) {
                            Ok(true) => CompareKind::Same,
                            Ok(false) => CompareKind::Different,
                            Err(ToolError::Cancelled) => return Err(ToolError::Cancelled),
                            Err(ToolError::Failed(why)) => {
                                report.skipped.push(Skipped {
                                    path: left.join(&path),
                                    why,
                                });
                                continue;
                            }
                        }
                    } else if close(a, b) {
                        CompareKind::Same
                    } else {
                        CompareKind::Different
                    }
                }
                (None, None) => continue,
            };
            report.rows.push(CompareRow {
                path,
                kind,
                left: left_meta,
                right: right_meta,
            });
        }
    }
    report.rows.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(report)
}

fn close(a: &Metadata, b: &Metadata) -> bool {
    match (a.modified(), b.modified()) {
        (Ok(a), Ok(b)) => a.duration_since(b).unwrap_or_else(|e| e.duration()) <= SLACK,
        _ => false,
    }
}

/// 兩個檔案的位元組是否完全一樣。
pub fn same_content(a: &Path, b: &Path, meter: &mut Meter) -> Result<bool, ToolError> {
    let fail = |path: &Path, e: &std::io::Error| {
        ToolError::Failed(fm_core::t!(tools::with_reason(
            &util::name_of(path),
            &util::why(e)
        )))
    };
    let mut first = util::open(a).map_err(|e| fail(a, &e))?;
    let mut second = util::open(b).map_err(|e| fail(b, &e))?;
    let size = |f: &std::fs::File, p: &Path| f.metadata().map(|m| m.len()).map_err(|e| fail(p, &e));
    if size(&first, a)? != size(&second, b)? {
        return Ok(false);
    }
    let (mut left, mut right) = (Vec::new(), Vec::new());
    loop {
        meter.check()?;
        left.clear();
        right.clear();
        (&mut first)
            .take(1 << 20)
            .read_to_end(&mut left)
            .map_err(|e| fail(a, &e))?;
        (&mut second)
            .take(1 << 20)
            .read_to_end(&mut right)
            .map_err(|e| fail(b, &e))?;
        if left != right {
            return Ok(false);
        }
        if left.is_empty() {
            return Ok(true);
        }
        meter.progress.bytes_done += left.len() as u64;
    }
}
