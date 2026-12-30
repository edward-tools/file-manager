//! 兩個文字檔的左右對照。

use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

use fm_core::tools::{Diff, DiffKind, DiffRow, DiffSide, NewlineCounts, ToolError};
use similar::{Algorithm, ChangeTag, DiffOp, TextDiff, capture_diff_slices_deadline};

use crate::compare::same_content;
use crate::text;
use crate::util::{self, Meter, Tick};

pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_LINES: usize = 200_000;
/// 單行太長就不找行內差異。
const MAX_INTRA: usize = 2000;
/// 差異太亂時不無限算下去。
const DEADLINE: Duration = Duration::from_secs(10);

struct Side {
    bytes: Vec<u8>,
    encoding: fm_core::tools::TextEncoding,
    text: String,
}

fn load(path: &Path) -> Result<Option<Side>, ToolError> {
    let mut bytes = Vec::new();
    util::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| util::failed(path, &e))?;
    let Some(encoding) = text::detect(&bytes) else {
        return Ok(None);
    };
    let text = text::decode_all(&bytes, encoding);
    Ok(Some(Side {
        bytes,
        encoding,
        text,
    }))
}

/// 切行（`\r\n`、`\n`、`\r`），不含換行字元。
fn split_lines(text: &str) -> (Vec<&str>, NewlineCounts) {
    let mut lines = Vec::new();
    let mut counts = NewlineCounts::default();
    let bytes = text.as_bytes();
    let (mut start, mut at) = (0, 0);
    while at < bytes.len() {
        let step = match (bytes[at], bytes.get(at + 1)) {
            (b'\r', Some(b'\n')) => {
                counts.crlf += 1;
                2
            }
            (b'\r', _) => {
                counts.cr += 1;
                1
            }
            (b'\n', _) => {
                counts.lf += 1;
                1
            }
            _ => {
                at += 1;
                continue;
            }
        };
        lines.push(&text[start..at]);
        at += step;
        start = at;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    (lines, counts)
}

pub fn files(left: &Path, right: &Path, tick: &mut Tick) -> Result<Diff, ToolError> {
    let mut meter = Meter::new(tick);
    let size = |p: &Path| {
        util::metadata(p)
            .map(|m| m.len())
            .map_err(|e| util::failed(p, &e))
    };
    let (a, b) = (size(left)?, size(right)?);
    meter.phase(fm_core::t!(tools::diffing), 0, a.max(b))?;
    let too_large = |same, limit: String| Ok(Diff::TooLarge { same, limit });
    if a.max(b) > MAX_BYTES {
        // 大檔只看是不是文字檔與是否相同。
        let mut head = Vec::new();
        util::open(left)
            .and_then(|f| f.take(64 * 1024).read_to_end(&mut head))
            .map_err(|e| util::failed(left, &e))?;
        let same = same_content(left, right, &mut meter)?;
        return if text::detect(&head).is_none() {
            Ok(Diff::Binary { same })
        } else {
            too_large(
                same,
                fm_core::t!(tools::over_mb(&(MAX_BYTES / 1024 / 1024))),
            )
        };
    }
    let (first, second) = (load(left)?, load(right)?);
    meter.check()?;
    let (Some(first), Some(second)) = (first, second) else {
        return Ok(Diff::Binary {
            same: same_content(left, right, &mut meter)?,
        });
    };
    let same_bytes = first.bytes == second.bytes;
    let (old, old_counts) = split_lines(&first.text);
    let (new, new_counts) = split_lines(&second.text);
    if old.len().max(new.len()) > MAX_LINES {
        return too_large(same_bytes, fm_core::t!(tools::over_lines(&MAX_LINES)));
    }
    let ops = capture_diff_slices_deadline(
        Algorithm::Myers,
        &old,
        &new,
        Some(Instant::now() + DEADLINE),
    );
    let mut rows = Vec::new();
    let mut blocks = Vec::new();
    let side = |lines: &[&str], at: usize, marks| DiffSide {
        number: at as u64 + 1,
        text: lines[at].to_owned(),
        marks,
    };
    for op in ops {
        meter.check()?;
        let (old_range, new_range) = (op.old_range(), op.new_range());
        if let DiffOp::Equal { .. } = op {
            for (i, j) in old_range.zip(new_range) {
                rows.push(DiffRow {
                    kind: DiffKind::Same,
                    left: Some(side(&old, i, Vec::new())),
                    right: Some(side(&new, j, Vec::new())),
                });
            }
            continue;
        }
        blocks.push(rows.len());
        for k in 0..old_range.len().max(new_range.len()) {
            let i = (k < old_range.len()).then(|| old_range.start + k);
            let j = (k < new_range.len()).then(|| new_range.start + k);
            let (kind, left_marks, right_marks) = match (i, j) {
                (Some(i), Some(j)) => {
                    let (a, b) = intra(old[i], new[j]);
                    (DiffKind::Changed, a, b)
                }
                (Some(_), None) => (DiffKind::Removed, Vec::new(), Vec::new()),
                _ => (DiffKind::Added, Vec::new(), Vec::new()),
            };
            rows.push(DiffRow {
                kind,
                left: i.map(|i| side(&old, i, left_marks)),
                right: j.map(|j| side(&new, j, right_marks)),
            });
        }
    }
    Ok(Diff::Text {
        rows,
        blocks,
        same_bytes,
        left: (first.encoding, old_counts.label()),
        right: (second.encoding, new_counts.label()),
    })
}

/// 一行裡不一樣的位元組範圍。兩行幾乎沒有共同處就不標（整行已經上色）。
fn intra(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let none = (Vec::new(), Vec::new());
    if old.len() > MAX_INTRA || new.len() > MAX_INTRA {
        return none;
    }
    let diff = TextDiff::from_chars(old, new);
    if diff.ratio() < 0.3 {
        return none;
    }
    let (mut left, mut right) = (Vec::<Range<usize>>::new(), Vec::<Range<usize>>::new());
    let (mut a, mut b) = (0, 0);
    let mark = |list: &mut Vec<Range<usize>>, range: Range<usize>| match list.last_mut() {
        Some(last) if last.end == range.start => last.end = range.end,
        _ => list.push(range),
    };
    for change in diff.iter_all_changes() {
        let n = change.value().len();
        match change.tag() {
            ChangeTag::Equal => {
                a += n;
                b += n;
            }
            ChangeTag::Delete => {
                mark(&mut left, a..a + n);
                a += n;
            }
            ChangeTag::Insert => {
                mark(&mut right, b..b + n);
                b += n;
            }
        }
    }
    (left, right)
}
