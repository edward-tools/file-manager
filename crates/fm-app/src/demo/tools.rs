//! 假的 `Tools`：照假資料夾算結果，不讀任何檔案。給 `--demo` 與測試用。
//! 內容相同與否只看大小。

use super::words::{d, name as named, path as localized};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use fm_core::api::{Entry, EntryKind, Receiver};
use fm_core::fileops::{file_name, stem_len};
use fm_core::tools::*;

use super::world::World;

/// 示範工具用的資料夾。
pub const DEMO_TOOLS: &str = r"D:\工具示範";

const PROJECT: &str = r"D:\專案\網站";

/// 空的相對路徑不接上去：接了會多一個結尾的反斜線。
fn under(root: &Path, relative: &Path) -> PathBuf {
    if relative.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(relative)
    }
}

pub struct DemoTools {
    world: Arc<World>,
    /// 只回進度、不回結果（測取消用）。
    pub hold: AtomicBool,
    held: Mutex<Vec<Box<dyn Fn() -> bool + Send>>>,
}

impl DemoTools {
    pub(super) fn new(world: Arc<World>) -> Self {
        Self {
            world,
            hold: AtomicBool::new(false),
            held: Mutex::default(),
        }
    }

    /// 停住的工作裡，有幾件已經被畫面取消。
    pub fn cancelled(&self) -> usize {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.iter().filter(|closed| closed()).count()
    }

    fn answer<T: Send + 'static>(&self, result: Result<T, ToolError>) -> Receiver<ToolEvent<T>> {
        let (sender, receiver) = async_channel::unbounded();
        if self.hold.load(Ordering::Relaxed) {
            let _ = sender.try_send(ToolEvent::Progress(ToolProgress {
                phase: d("比對內容", "Comparing contents"),
                done: 3,
                total: 8,
                current: localized(r"D:\工具示範\大影片.mp4"),
                ..Default::default()
            }));
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            held.push(Box::new(move || sender.is_closed()));
        } else {
            let _ = sender.try_send(match result {
                Ok(value) => ToolEvent::Done(value),
                Err(why) => ToolEvent::Failed(why.message().to_owned()),
            });
        }
        receiver
    }

    fn entries(&self, folder: &Path) -> Vec<Entry> {
        self.world.entries(folder).unwrap_or_default()
    }

    /// `path` 底下所有檔案。
    fn walk(&self, path: &Path, out: &mut Vec<Entry>) {
        for entry in self.entries(path) {
            match entry.kind {
                EntryKind::Folder if !entry.flags.link => self.walk(&entry.location, out),
                EntryKind::File => out.push(entry),
                _ => {}
            }
        }
    }

    fn duplicate_report(&self, roots: &[PathBuf]) -> DupReport {
        let mut files = Vec::new();
        for root in roots {
            match self.world.find(root) {
                Some(entry) if entry.kind == EntryKind::File => files.push(entry),
                _ => self.walk(root, &mut files),
            }
        }
        let mut sizes: BTreeMap<u64, Vec<DupFile>> = BTreeMap::new();
        for entry in &files {
            let size = entry.size.unwrap_or(0);
            sizes.entry(size).or_default().push(DupFile {
                path: entry.location.clone(),
                size,
                modified: entry.modified,
            });
        }
        let mut groups: Vec<DupGroup> = sizes
            .into_iter()
            .filter(|(size, files)| *size > 0 && files.len() > 1)
            .map(|(size, mut files)| {
                files.sort_by_key(|f| f.modified);
                DupGroup { size, files }
            })
            .collect();
        groups.reverse();
        DupReport {
            groups,
            scanned: files.len() as u64,
            hard_links: 0,
            skipped: Vec::new(),
        }
    }

    fn compare_level(
        &self,
        left: &Path,
        right: &Path,
        relative: &Path,
        rows: &mut Vec<CompareRow>,
    ) {
        let meta = |e: &Entry| CompareMeta {
            is_dir: e.kind == EntryKind::Folder,
            size: e.size.unwrap_or(0),
            modified: e.modified,
        };
        let mut names: BTreeMap<String, (Option<Entry>, Option<Entry>)> = BTreeMap::new();
        for entry in self.entries(&under(left, relative)) {
            let key = entry.display.to_lowercase();
            names.entry(key).or_default().0 = Some(entry);
        }
        for entry in self.entries(&under(right, relative)) {
            let key = entry.display.to_lowercase();
            names.entry(key).or_default().1 = Some(entry);
        }
        for (_, (a, b)) in names {
            let Some(name) = a.as_ref().or(b.as_ref()).map(|e| e.name.clone()) else {
                continue;
            };
            let path = relative.join(name);
            let kind = match (&a, &b) {
                (Some(_), None) => CompareKind::LeftOnly,
                (None, Some(_)) => CompareKind::RightOnly,
                (Some(a), Some(b)) if a.kind == EntryKind::Folder && b.kind == a.kind => {
                    self.compare_level(left, right, &path, rows);
                    continue;
                }
                (Some(a), Some(b)) if a.size == b.size => CompareKind::Same,
                _ => CompareKind::Different,
            };
            rows.push(CompareRow {
                path,
                kind,
                left: a.as_ref().map(meta),
                right: b.as_ref().map(meta),
            });
        }
    }

    fn join(&self, part: &Path) -> Result<JoinPlan, ToolError> {
        let folder = part.parent().unwrap_or(part);
        let name = file_name(part);
        let Some((base, _)) = parse_part(&name) else {
            return Err(ToolError::Failed(
                d("這不是分割片。", "This isn't a split part.").into(),
            ));
        };
        let entries = self.entries(folder);
        let parts: BTreeMap<u32, u64> = entries
            .iter()
            .filter_map(|e| {
                let (other, n) = parse_part(&e.display)?;
                (other == base).then(|| (n, e.size.unwrap_or(0)))
            })
            .collect();
        let last = parts.keys().last().copied().unwrap_or(0);
        let missing: Vec<String> = (1..=last)
            .filter(|n| !parts.contains_key(n))
            .map(|n| format!("{base}.{n:03}"))
            .collect();
        Ok(JoinPlan {
            first: folder.join(format!("{base}.001")),
            name: base.to_string(),
            parts: parts.len() as u32,
            bytes: parts.values().sum(),
            missing_total: missing.len() as u32,
            missing,
            sha256: entries
                .iter()
                .any(|e| *e.display == format!("{base}.sha256"))
                .then(|| d("示範", "Demo").into()),
        })
    }

    fn diff_of(&self, left: &Path, right: &Path) -> Result<Diff, ToolError> {
        let (Some(a), Some(b)) = (self.world.find(left), self.world.find(right)) else {
            return Err(ToolError::Failed(d("找不到了", "Not found").into()));
        };
        let same = a.size == b.size;
        let text = |p: &Path| {
            let name = file_name(p);
            let extension = &name[stem_len(&name, false)..];
            [".txt", ".md", ".csv", ".log", ".rs", ".toml"]
                .iter()
                .any(|e| extension.eq_ignore_ascii_case(e))
        };
        if !text(left) || !text(right) {
            return Ok(Diff::Binary { same });
        }
        let side = |number: u64, text: &str, marks: Vec<std::ops::Range<usize>>| {
            Some(DiffSide {
                number,
                text: text.to_owned(),
                marks,
            })
        };
        let marked = |line: &str, word: &str| {
            line.find(word)
                .map(|at| std::iter::once(at..at + word.len()).collect())
                .unwrap_or_default()
        };
        let mut rows = Vec::new();
        let mut blocks = Vec::new();
        let (mut l, mut r) = (0, 0);
        for i in 1..=60 {
            let line = match fm_core::i18n::lang() {
                fm_core::i18n::Lang::Zh => format!("第 {i} 項：例行檢查完成，沒有異常。"),
                fm_core::i18n::Lang::En => format!("Item {i}: routine check done, no issues."),
            };
            let push = |rows: &mut Vec<DiffRow>, kind, left, right| {
                rows.push(DiffRow { kind, left, right })
            };
            match i {
                _ if same => {
                    l += 1;
                    r += 1;
                    push(
                        &mut rows,
                        DiffKind::Same,
                        side(l, &line, vec![]),
                        side(r, &line, vec![]),
                    );
                }
                5 => {
                    l += 1;
                    r += 1;
                    let old = d(
                        "出貨日期：2026-11-30，數量 120 箱",
                        "Ship date: 2026-11-30, quantity 120 boxes",
                    );
                    let new = d(
                        "出貨日期：2026-12-15，數量 150 箱",
                        "Ship date: 2026-12-15, quantity 150 boxes",
                    );
                    blocks.push(rows.len());
                    rows.push(DiffRow {
                        kind: DiffKind::Changed,
                        left: side(
                            l,
                            old,
                            marked(old, d("11-30，數量 120", "11-30, quantity 120")),
                        ),
                        right: side(
                            r,
                            new,
                            marked(new, d("12-15，數量 150", "12-15, quantity 150")),
                        ),
                    });
                }
                24 => {
                    r += 1;
                    blocks.push(rows.len());
                    push(
                        &mut rows,
                        DiffKind::Added,
                        None,
                        side(
                            r,
                            d(
                                "新增：倉庫改到二號碼頭。",
                                "Added: the warehouse moves to Pier 2.",
                            ),
                            vec![],
                        ),
                    );
                    l += 1;
                    r += 1;
                    push(
                        &mut rows,
                        DiffKind::Same,
                        side(l, &line, vec![]),
                        side(r, &line, vec![]),
                    );
                }
                45 => {
                    l += 1;
                    blocks.push(rows.len());
                    push(
                        &mut rows,
                        DiffKind::Removed,
                        side(
                            l,
                            d(
                                "刪掉：舊的聯絡人王先生。",
                                "Removed: the old contact, Mr. Wang.",
                            ),
                            vec![],
                        ),
                        None,
                    );
                }
                _ => {
                    l += 1;
                    r += 1;
                    push(
                        &mut rows,
                        DiffKind::Same,
                        side(l, &line, vec![]),
                        side(r, &line, vec![]),
                    );
                }
            }
        }
        Ok(Diff::Text {
            rows,
            blocks,
            same_bytes: same,
            left: (TextEncoding::Utf8, "CRLF"),
            right: (TextEncoding::Utf8, "CRLF"),
        })
    }
}

impl Tools for DemoTools {
    fn duplicates(&self, roots: Vec<PathBuf>) -> Receiver<ToolEvent<DupReport>> {
        self.answer(Ok(self.duplicate_report(&roots)))
    }

    fn largest(&self, roots: Vec<PathBuf>, limit: usize) -> Receiver<ToolEvent<LargestReport>> {
        let mut found = Vec::new();
        for root in &roots {
            self.walk(root, &mut found);
        }
        let scanned = found.len() as u64;
        let mut files: Vec<DupFile> = found
            .into_iter()
            .map(|e| DupFile {
                path: e.location.clone(),
                size: e.size.unwrap_or(0),
                modified: e.modified,
            })
            .collect();
        files.sort_by(|a, b| (b.size, &a.path).cmp(&(a.size, &b.path)));
        files.truncate(limit);
        self.answer(Ok(LargestReport {
            files,
            scanned,
            skipped: Vec::new(),
        }))
    }

    fn changed(&self, _: Vec<DupFile>) -> Receiver<ToolEvent<Vec<PathBuf>>> {
        self.answer(Ok(Vec::new()))
    }

    fn compare(
        &self,
        left: PathBuf,
        right: PathBuf,
        by_content: bool,
    ) -> Receiver<ToolEvent<CompareReport>> {
        let mut rows = Vec::new();
        self.compare_level(&left, &right, Path::new(""), &mut rows);
        self.answer(Ok(CompareReport {
            left,
            right,
            by_content,
            rows,
            skipped: Vec::new(),
        }))
    }

    fn diff(&self, left: PathBuf, right: PathBuf) -> Receiver<ToolEvent<Diff>> {
        self.answer(self.diff_of(&left, &right))
    }

    fn text_preview(
        &self,
        path: PathBuf,
        from: Option<TextEncoding>,
        to: TextEncoding,
        newline: Newline,
    ) -> Receiver<ToolEvent<TextPreview>> {
        let detected = if file_name(&path).contains("big5") {
            TextEncoding::Big5
        } else {
            TextEncoding::Utf8
        };
        let from = from.unwrap_or(detected);
        // 示範：舊的非 Unicode 編碼裝不下「✓」。
        let loses = matches!(
            to,
            TextEncoding::Big5 | TextEncoding::Gbk | TextEncoding::ShiftJis | TextEncoding::Western
        );
        let text = d(
            "客戶名稱,訂單日期,金額,備註\n大安商行,2026-03-14,12800,已出貨 ✓\n松山企業社,2026-04-02,4560,月底結帳\n",
            "Customer,Order date,Amount,Note\nNorth Store,2026-03-14,12800,Shipped ✓\nHill Trading,2026-04-02,4560,Billed at month end\n",
        );
        let _ = newline;
        self.answer(Ok(TextPreview {
            detected,
            from,
            to,
            newlines: NewlineCounts {
                crlf: 3,
                lf: 0,
                cr: 0,
            },
            text: text.into(),
            whole: true,
            lines: 3,
            unreadable: u64::from(from != detected) * 6,
            unmappable: u64::from(loses),
            places: if loses {
                vec![BadChar {
                    line: 2,
                    column: 29,
                    ch: '✓',
                }]
            } else {
                Vec::new()
            },
        }))
    }

    fn join_plan(&self, first: PathBuf) -> Receiver<ToolEvent<JoinPlan>> {
        self.answer(self.join(&first))
    }

    fn git_status(&self, folder: PathBuf) -> Receiver<ToolEvent<Option<GitStatus>>> {
        let found = (folder == Path::new(&localized(PROJECT))).then(|| GitStatus {
            root: localized(PROJECT).into(),
            branch: "main".into(),
            detached: false,
            changed: 2,
            added: 1,
            untracked: 1,
            deleted: 0,
            untracked_folder: false,
            marks: [
                ("README.md", GitMark::Changed),
                ("main.rs", GitMark::Added),
                (&named("報價單.csv"), GitMark::Untracked),
                ("crates", GitMark::Inside),
            ]
            .into_iter()
            .map(|(name, mark)| (name.to_string(), mark))
            .collect(),
        });
        let (sender, receiver) = async_channel::unbounded();
        let _ = sender.try_send(ToolEvent::Done(found));
        receiver
    }
}
