//! 「工具 ▸」的視窗狀態與指令：找重複、比較資料夾、比對檔案、圖片、編碼、分割合併。
//! 讀檔的部分都交給 `fm_core::tools::Tools`，寫檔走一般的檔案動作（`Request::Make`）。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fm_core::api::Receiver;
use fm_core::fileops::file_name;
use fm_core::ops::{Request, Target};
use fm_core::tools::{
    CompareKind, CompareReport, Diff, DupFile, DupReport, ImageEdit, ImageKind, JoinPlan,
    LargestReport, Make, Newline, Resize, TextEncoding, TextPreview, ToolEvent, ToolProgress, Turn,
    parse_part,
};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::{Dialog, Main};

/// 一個要等結果的視窗內容。
pub enum Load<T> {
    Working(ToolProgress),
    Ready(T),
    Failed(SharedString),
}

impl<T> Load<T> {
    fn waiting() -> Self {
        Load::Working(ToolProgress::default())
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(value) => Some(value),
            _ => None,
        }
    }
}

/// 選單上的工具項目。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolItem {
    Duplicates,
    Largest,
    CompareFolders,
    CompareFiles,
    Images,
    Encoding,
    Split,
    Join,
}

pub enum ToolDialog {
    Duplicates(Box<DupForm>),
    Largest(Box<LargestForm>),
    Compare(Box<CompareForm>),
    Diff(Box<DiffForm>),
    Images(Box<ImageForm>),
    Encode(Box<EncodeForm>),
    Split(Box<SplitForm>),
    Join(Box<JoinForm>),
}

impl ToolDialog {
    fn id(&self) -> u64 {
        match self {
            ToolDialog::Duplicates(f) => f.id,
            ToolDialog::Largest(f) => f.id,
            ToolDialog::Compare(f) => f.id,
            ToolDialog::Diff(f) => f.id,
            ToolDialog::Encode(f) => f.id,
            ToolDialog::Join(f) => f.id,
            ToolDialog::Images(_) | ToolDialog::Split(_) => 0,
        }
    }

    pub(crate) fn first_input(&self) -> Option<Entity<InputState>> {
        None
    }
}

// ---- 找重複檔案 ----

#[derive(Clone, Copy)]
pub enum DupRow {
    Group(usize),
    File(usize, usize),
}

pub struct DupView {
    pub report: Arc<DupReport>,
    pub rows: Vec<DupRow>,
    /// （組, 組裡第幾個）
    pub checked: HashSet<(usize, usize)>,
}

impl DupView {
    fn new(report: DupReport) -> Self {
        let rows = report
            .groups
            .iter()
            .enumerate()
            .flat_map(|(g, group)| {
                std::iter::once(DupRow::Group(g))
                    .chain((0..group.files.len()).map(move |i| DupRow::File(g, i)))
            })
            .collect();
        DupView {
            report: Arc::new(report),
            rows,
            checked: HashSet::new(),
        }
    }

    pub fn picked(&self) -> Vec<DupFile> {
        let mut picked: Vec<(usize, usize)> = self.checked.iter().copied().collect();
        picked.sort_unstable();
        picked
            .into_iter()
            .map(|(g, i)| self.report.groups[g].files[i].clone())
            .collect()
    }

    pub fn picked_bytes(&self) -> u64 {
        self.checked
            .iter()
            .map(|&(g, _)| self.report.groups[g].size)
            .sum()
    }

    /// 整組都勾了的組數。
    pub fn emptied_groups(&self) -> usize {
        self.report
            .groups
            .iter()
            .enumerate()
            .filter(|(g, group)| (0..group.files.len()).all(|i| self.checked.contains(&(*g, i))))
            .count()
    }
}

pub struct DupForm {
    pub id: u64,
    pane: u64,
    pub roots: Vec<PathBuf>,
    pub state: Load<DupView>,
    /// 丟進回收筒前的再確認。
    pub checking: bool,
    _task: Task<()>,
}

// ---- 找最大的檔案 ----

/// 列出前面這麼多個。
pub const LARGEST: usize = 200;

pub struct LargestView {
    pub report: Arc<LargestReport>,
    pub checked: HashSet<usize>,
}

pub struct LargestForm {
    pub id: u64,
    pane: u64,
    pub roots: Vec<PathBuf>,
    pub state: Load<LargestView>,
    /// 丟進回收筒前的再確認。
    pub checking: bool,
    _task: Task<()>,
}

// ---- 比較資料夾 ----

pub struct CompareView {
    pub report: Arc<CompareReport>,
    /// 目前看得到的列。
    pub visible: Vec<usize>,
    pub checked: HashSet<usize>,
}

pub struct CompareForm {
    pub id: u64,
    pane: u64,
    pub left: PathBuf,
    pub right: PathBuf,
    pub by_content: bool,
    /// 依 [`CompareKind`] 的順序：只在左、只在右、不同、相同。
    pub show: [bool; 4],
    pub state: Load<CompareView>,
    _task: Task<()>,
}

pub fn kind_index(kind: CompareKind) -> usize {
    match kind {
        CompareKind::LeftOnly => 0,
        CompareKind::RightOnly => 1,
        CompareKind::Different => 2,
        CompareKind::Same => 3,
    }
}

fn shown_rows(report: &CompareReport, show: [bool; 4]) -> Vec<usize> {
    report
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| show[kind_index(row.kind)])
        .map(|(i, _)| i)
        .collect()
}

// ---- 比對檔案 ----

pub struct DiffForm {
    pub id: u64,
    pub left: PathBuf,
    pub right: PathBuf,
    pub state: Load<Arc<Diff>>,
    /// 目前停在第幾處不同。
    pub at: usize,
    /// 長行往右看了幾個字。
    pub shift: usize,
    pub scroll: UniformListScrollHandle,
    _task: Task<()>,
}

// ---- 圖片 ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeMode {
    Keep,
    Percent,
    Fit,
}

pub struct ImageForm {
    pane: u64,
    pub items: Vec<PathBuf>,
    pub format: Option<ImageKind>,
    pub mode: ResizeMode,
    pub quality: Entity<InputState>,
    pub percent: Entity<InputState>,
    pub width: Entity<InputState>,
    pub height: Entity<InputState>,
    pub turn: Turn,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub error: Option<&'static str>,
    _typed: Vec<Subscription>,
}

impl ImageForm {
    /// 有沒有任何一張會存成 JPG。
    pub fn writes_jpeg(&self) -> bool {
        match self.format {
            Some(kind) => kind == ImageKind::Jpeg,
            None => self.items.iter().any(|p| {
                p.extension().is_some_and(|e| {
                    ["jpg", "jpeg", "jfif"]
                        .iter()
                        .any(|j| e.eq_ignore_ascii_case(j))
                })
            }),
        }
    }
}

/// 打字框裡的數字。空白是 `Ok(None)`。
fn number(text: &str, range: std::ops::RangeInclusive<u32>) -> Result<Option<u32>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse()
        .ok()
        .filter(|n| range.contains(n))
        .map(Some)
        .ok_or(())
}

// ---- 編碼 ----

pub struct EncodeForm {
    pub id: u64,
    pane: u64,
    pub item: PathBuf,
    /// `None`：自動判斷。
    pub from: Option<TextEncoding>,
    pub to: TextEncoding,
    pub newline: Newline,
    pub state: Load<TextPreview>,
    _task: Task<()>,
}

// ---- 分割與合併 ----

/// 分割大小的現成選項（位元組）；`None` 是自己填。
pub const SPLIT_SIZES: [(&str, u64); 5] = [
    ("10 MB", 10 << 20),
    ("25 MB", 25 << 20),
    ("100 MB", 100 << 20),
    ("700 MB", 700 << 20),
    ("4 GB (FAT32)", (4 << 30) - (1 << 20)),
];

/// 常用大小在畫面上的寫法。
pub fn split_label(label: &'static str) -> &'static str {
    if label.ends_with("(FAT32)") {
        fm_core::t!(app_tools::split::fat32)
    } else {
        label
    }
}

pub struct SplitForm {
    pane: u64,
    pub item: PathBuf,
    pub size: u64,
    pub preset: Option<usize>,
    pub custom: Entity<InputState>,
    _typed: Subscription,
}

impl SplitForm {
    /// 每片大小；自訂欄打錯是 `None`。
    pub fn part_size(&self, custom: &str) -> Option<u64> {
        match self.preset {
            Some(at) => Some(SPLIT_SIZES[at].1),
            None => number(custom, 1..=u32::MAX)
                .ok()
                .flatten()
                .map(|mb| u64::from(mb) << 20),
        }
    }
}

pub struct JoinForm {
    pub id: u64,
    pane: u64,
    pub first: PathBuf,
    pub state: Load<JoinPlan>,
    _task: Task<()>,
}

/// 選單判斷用：`名稱.001` 這種分割片。
pub fn is_part(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| parse_part(&n.to_string_lossy()).is_some())
}

/// 看起來可能是文字檔（已知是二進位的類型不列「文字編碼轉換」）。
pub fn maybe_text(path: &Path) -> bool {
    const BINARY: &[&str] = &[
        "exe", "dll", "sys", "bin", "msi", "iso", "img", "zip", "7z", "rar", "gz", "bz2", "xz",
        "zst", "tar", "tgz", "cab", "jpg", "jpeg", "png", "gif", "bmp", "webp", "tif", "tiff",
        "ico", "heic", "avif", "mp3", "wav", "flac", "aac", "m4a", "ogg", "mp4", "mkv", "avi",
        "mov", "wmv", "webm", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods",
        "odp", "class", "jar", "pdb", "obj", "lib", "so", "o", "db", "sqlite", "ttf", "otf",
        "woff", "woff2", "lnk",
    ];
    !path.extension().is_some_and(|e| {
        let e = e.to_string_lossy().to_ascii_lowercase();
        BINARY.contains(&e.as_str())
    })
}

impl Main {
    /// 選單打開當下的對象交給對應的視窗。
    pub(crate) fn run_tool(
        &mut self,
        item: ToolItem,
        pane: u64,
        items: Vec<PathBuf>,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match item {
            ToolItem::Largest => {
                let roots = if items.is_empty() {
                    folder.into_iter().collect()
                } else {
                    items
                };
                self.find_largest(pane, roots, window, cx);
            }
            ToolItem::Duplicates => {
                let roots = if items.is_empty() {
                    folder.into_iter().collect()
                } else {
                    items
                };
                self.find_duplicates(pane, roots, window, cx);
            }
            ToolItem::CompareFolders => {
                if let Some((left, right)) = self.both_folders() {
                    self.compare_folders(pane, left, right, false, window, cx);
                }
            }
            ToolItem::CompareFiles => {
                if let [left, right] = &items[..] {
                    self.compare_files(left.clone(), right.clone(), window, cx);
                }
            }
            ToolItem::Images => self.open_images(pane, items, window, cx),
            ToolItem::Encoding => {
                if let Some(item) = items.into_iter().next() {
                    self.open_encode(pane, item, window, cx);
                }
            }
            ToolItem::Split => {
                if let Some(item) = items.into_iter().next() {
                    self.open_split(pane, item, window, cx);
                }
            }
            ToolItem::Join => {
                if let Some(item) = items.into_iter().next() {
                    self.open_join(pane, item, window, cx);
                }
            }
        }
    }

    /// 雙欄、兩邊都是本機資料夾時（左, 右）。
    pub(crate) fn both_folders(&self) -> Option<(PathBuf, PathBuf)> {
        let ids: Vec<u64> = self.ws.tab().visible().iter().map(|p| p.id).collect();
        let [left, right] = ids[..] else {
            return None;
        };
        if self.showing_results(left) || self.showing_results(right) {
            return None;
        }
        Some((self.folder_of(left)?, self.folder_of(right)?))
    }

    /// 收結果：只更新同一個編號的視窗（含排隊中的）。
    fn listen<T: Send + 'static>(
        &mut self,
        id: u64,
        receiver: Receiver<ToolEvent<T>>,
        apply: impl Fn(&mut ToolDialog, ToolEvent<T>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Ok(mut event) = receiver.recv().await {
                // 進度很多時只畫最後一個。
                while matches!(event, ToolEvent::Progress(_))
                    && let Ok(next) = receiver.try_recv()
                {
                    event = next;
                }
                let last = !matches!(event, ToolEvent::Progress(_));
                let alive = this.update(cx, |main, cx| {
                    let shown = main.files.dialog.iter_mut().chain(&mut main.files.waiting);
                    for dialog in shown {
                        if let Dialog::Tool(tool) = dialog
                            && tool.id() == id
                        {
                            apply(tool, event);
                            break;
                        }
                    }
                    cx.notify();
                });
                if last || alive.is_err() {
                    break;
                }
            }
        })
    }

    fn next_tool(&mut self) -> u64 {
        self.tool_seq += 1;
        self.tool_seq
    }

    fn show_tool(&mut self, tool: ToolDialog, window: &mut Window, cx: &mut Context<Self>) {
        self.show_dialog(Dialog::Tool(tool), window, cx);
    }

    /// 目前最上面的工具視窗。
    pub(crate) fn tool_dialog(&mut self) -> Option<&mut ToolDialog> {
        match &mut self.files.dialog {
            Some(Dialog::Tool(tool)) => Some(tool),
            _ => None,
        }
    }

    /// 收掉工具視窗，送出會寫檔的那一件。
    fn submit_make(&mut self, pane: u64, make: Make, window: &mut Window, cx: &mut Context<Self>) {
        self.end_dialog(window, cx);
        if self.ready(cx).is_none() {
            return;
        }
        let op = self.new_op(pane, Request::Make(make));
        self.submit(op, window, cx);
    }

    // ---- 找重複 ----

    pub(crate) fn find_duplicates(
        &mut self,
        pane: u64,
        roots: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        if roots.is_empty() {
            return;
        }
        let id = self.next_tool();
        let task = self.listen(
            id,
            tools.duplicates(roots.clone()),
            |tool, event| {
                if let ToolDialog::Duplicates(form) = tool {
                    form.state = match event {
                        ToolEvent::Progress(p) => Load::Working(p),
                        ToolEvent::Done(report) => Load::Ready(DupView::new(report)),
                        ToolEvent::Failed(why) => Load::Failed(why.into()),
                    };
                }
            },
            cx,
        );
        let form = DupForm {
            id,
            pane,
            roots,
            state: Load::waiting(),
            checking: false,
            _task: task,
        };
        self.show_tool(ToolDialog::Duplicates(Box::new(form)), window, cx);
    }

    fn dup_view(&mut self) -> Option<&mut DupView> {
        match self.tool_dialog()? {
            ToolDialog::Duplicates(form) if !form.checking => match &mut form.state {
                Load::Ready(view) => Some(view),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn toggle_duplicate(&mut self, group: usize, index: usize, cx: &mut Context<Self>) {
        if let Some(view) = self.dup_view() {
            if !view.checked.remove(&(group, index)) {
                view.checked.insert((group, index));
            }
            cx.notify();
        }
    }

    /// `true`：每組除了最早的那一個都勾；`false`：全部不勾。
    pub fn check_duplicates(&mut self, newer: bool, cx: &mut Context<Self>) {
        if let Some(view) = self.dup_view() {
            view.checked.clear();
            if newer {
                for (g, group) in view.report.groups.iter().enumerate() {
                    view.checked.extend((1..group.files.len()).map(|i| (g, i)));
                }
            }
            cx.notify();
        }
    }

    /// 勾起來的丟回收筒。先確認掃描之後沒有被改過。
    pub fn recycle_duplicates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.dup_view() else {
            return;
        };
        let picked = view.picked();
        self.recycle_scanned(picked, window, cx);
    }

    fn recycle_scanned(
        &mut self,
        picked: Vec<DupFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        if picked.is_empty() {
            return;
        }
        let id = match self.tool_dialog() {
            Some(ToolDialog::Duplicates(form)) => {
                form.checking = true;
                form.id
            }
            Some(ToolDialog::Largest(form)) => {
                form.checking = true;
                form.id
            }
            _ => return,
        };
        // 清單在按下的這一刻固定：核對與回收都用這一份。
        let receiver = tools.changed(picked.clone());
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                let ToolEvent::Done(changed) = event else {
                    continue;
                };
                let _ = this.update_in(cx, |main, window, cx| {
                    main.recycle_checked(id, picked, changed, window, cx)
                });
                break;
            }
        })
        .detach();
        cx.notify();
    }

    fn recycle_checked(
        &mut self,
        id: u64,
        picked: Vec<DupFile>,
        changed: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 使用者在等的時候關掉視窗就不做。
        let pane = match self.tool_dialog() {
            Some(ToolDialog::Duplicates(form)) if form.id == id => form.pane,
            Some(ToolDialog::Largest(form)) if form.id == id => form.pane,
            _ => return,
        };
        let items: Vec<Target> = picked
            .into_iter()
            .filter(|f| !changed.contains(&f.path))
            .map(|f| Target {
                path: f.path,
                id: None,
            })
            .collect();
        self.end_dialog(window, cx);
        if !changed.is_empty() {
            self.say(
                fm_core::t!(app_tools::changed_since_scan(changed.len())),
                cx,
            );
        }
        if items.is_empty() || self.ready(cx).is_none() {
            return;
        }
        let mut op = self.new_op(pane, Request::Recycle { items });
        op.reveal = false;
        self.submit(op, window, cx);
    }

    // ---- 找最大的檔案 ----

    pub(crate) fn find_largest(
        &mut self,
        pane: u64,
        roots: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        if roots.is_empty() {
            return;
        }
        let id = self.next_tool();
        let task = self.listen(
            id,
            tools.largest(roots.clone(), LARGEST),
            |tool, event| {
                if let ToolDialog::Largest(form) = tool {
                    form.state = match event {
                        ToolEvent::Progress(p) => Load::Working(p),
                        ToolEvent::Done(report) => Load::Ready(LargestView {
                            report: Arc::new(report),
                            checked: HashSet::new(),
                        }),
                        ToolEvent::Failed(why) => Load::Failed(why.into()),
                    };
                }
            },
            cx,
        );
        let form = LargestForm {
            id,
            pane,
            roots,
            state: Load::waiting(),
            checking: false,
            _task: task,
        };
        self.show_tool(ToolDialog::Largest(Box::new(form)), window, cx);
    }

    fn largest_view(&mut self) -> Option<&mut LargestView> {
        match self.tool_dialog()? {
            ToolDialog::Largest(form) if !form.checking => match &mut form.state {
                Load::Ready(view) => Some(view),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn toggle_largest(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(view) = self.largest_view() {
            if !view.checked.remove(&index) {
                view.checked.insert(index);
            }
            cx.notify();
        }
    }

    pub fn recycle_largest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.largest_view() else {
            return;
        };
        let mut picked: Vec<usize> = view.checked.iter().copied().collect();
        picked.sort_unstable();
        let picked = picked
            .into_iter()
            .map(|i| view.report.files[i].clone())
            .collect();
        self.recycle_scanned(picked, window, cx);
    }

    // ---- 比較資料夾 ----

    fn compare_task(
        &mut self,
        id: u64,
        left: PathBuf,
        right: PathBuf,
        by_content: bool,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        let receiver = self.tools.as_ref()?.compare(left, right, by_content);
        Some(self.listen(
            id,
            receiver,
            |tool, event| {
                if let ToolDialog::Compare(form) = tool {
                    form.state = match event {
                        ToolEvent::Progress(p) => Load::Working(p),
                        ToolEvent::Done(report) => Load::Ready(CompareView {
                            visible: shown_rows(&report, form.show),
                            checked: HashSet::new(),
                            report: Arc::new(report),
                        }),
                        ToolEvent::Failed(why) => Load::Failed(why.into()),
                    };
                }
            },
            cx,
        ))
    }

    fn compare_folders(
        &mut self,
        pane: u64,
        left: PathBuf,
        right: PathBuf,
        by_content: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_tool();
        let Some(task) = self.compare_task(id, left.clone(), right.clone(), by_content, cx) else {
            return;
        };
        let form = CompareForm {
            id,
            pane,
            left,
            right,
            by_content,
            show: [true, true, true, false],
            state: Load::waiting(),
            _task: task,
        };
        self.show_tool(ToolDialog::Compare(Box::new(form)), window, cx);
    }

    /// 「比內容」打勾與否：重新比一次。
    pub fn toggle_compare_content(&mut self, cx: &mut Context<Self>) {
        let Some(ToolDialog::Compare(form)) = self.tool_dialog() else {
            return;
        };
        let (left, right, by_content) = (form.left.clone(), form.right.clone(), !form.by_content);
        let id = self.next_tool();
        let Some(task) = self.compare_task(id, left, right, by_content, cx) else {
            return;
        };
        if let Some(ToolDialog::Compare(form)) = self.tool_dialog() {
            form.id = id;
            form.by_content = by_content;
            form.state = Load::waiting();
            form._task = task;
        }
        cx.notify();
    }

    pub fn toggle_compare_kind(&mut self, kind: CompareKind, cx: &mut Context<Self>) {
        if let Some(ToolDialog::Compare(form)) = self.tool_dialog() {
            let at = kind_index(kind);
            form.show[at] = !form.show[at];
            if let Load::Ready(view) = &mut form.state {
                view.visible = shown_rows(&view.report, form.show);
                // 看不到的不留勾。
                let visible: HashSet<usize> = view.visible.iter().copied().collect();
                view.checked.retain(|i| visible.contains(i));
            }
            cx.notify();
        }
    }

    pub fn toggle_compare_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(ToolDialog::Compare(form)) = self.tool_dialog()
            && let Load::Ready(view) = &mut form.state
        {
            if !view.checked.remove(&row) {
                view.checked.insert(row);
            }
            cx.notify();
        }
    }

    pub fn check_compare_rows(&mut self, all: bool, cx: &mut Context<Self>) {
        if let Some(ToolDialog::Compare(form)) = self.tool_dialog()
            && let Load::Ready(view) = &mut form.state
        {
            view.checked.clear();
            if all {
                view.checked.extend(view.visible.iter().copied());
            }
            cx.notify();
        }
    }

    /// 勾起來的項目複製到另一邊；走一般的複製，同名時照常詢問。
    pub fn copy_compared(&mut self, to_right: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ToolDialog::Compare(form)) = self.tool_dialog() else {
            return;
        };
        let Load::Ready(view) = &form.state else {
            return;
        };
        let (from, to) = if to_right {
            (&form.left, &form.right)
        } else {
            (&form.right, &form.left)
        };
        // 一次複製只有一個目的資料夾：照目的地分組。
        let mut groups: BTreeMap<PathBuf, Vec<Target>> = BTreeMap::new();
        let mut chosen: Vec<usize> = view.checked.iter().copied().collect();
        chosen.sort_unstable();
        for index in chosen {
            let row = &view.report.rows[index];
            let there = if to_right { row.left } else { row.right };
            if there.is_none() {
                continue;
            }
            let into = match row.path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => to.join(parent),
                _ => to.clone(),
            };
            groups.entry(into).or_default().push(Target {
                path: from.join(&row.path),
                id: None,
            });
        }
        if groups.is_empty() {
            return;
        }
        let pane = form.pane;
        self.end_dialog(window, cx);
        if self.ready(cx).is_none() {
            return;
        }
        for (into, items) in groups {
            let mut op = self.new_op(pane, Request::Copy { items, into });
            op.reveal = false;
            self.submit(op, window, cx);
        }
    }

    // ---- 比對檔案 ----

    fn compare_files(
        &mut self,
        left: PathBuf,
        right: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        let id = self.next_tool();
        let task = self.listen(
            id,
            tools.diff(left.clone(), right.clone()),
            |tool, event| {
                if let ToolDialog::Diff(form) = tool {
                    form.state = match event {
                        ToolEvent::Progress(p) => Load::Working(p),
                        ToolEvent::Done(diff) => {
                            if let Diff::Text { blocks, .. } = &diff
                                && let Some(&first) = blocks.first()
                            {
                                form.scroll
                                    .scroll_to_item(first.saturating_sub(3), ScrollStrategy::Top);
                            }
                            Load::Ready(Arc::new(diff))
                        }
                        ToolEvent::Failed(why) => Load::Failed(why.into()),
                    };
                }
            },
            cx,
        );
        let form = DiffForm {
            id,
            left,
            right,
            state: Load::waiting(),
            at: 0,
            shift: 0,
            scroll: UniformListScrollHandle::new(),
            _task: task,
        };
        self.show_tool(ToolDialog::Diff(Box::new(form)), window, cx);
    }

    /// 上一處／下一處。
    pub fn jump_difference(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(ToolDialog::Diff(form)) = self.tool_dialog() else {
            return;
        };
        let Load::Ready(diff) = &form.state else {
            return;
        };
        let Diff::Text { blocks, .. } = diff.as_ref() else {
            return;
        };
        if blocks.is_empty() {
            return;
        }
        form.at = if forward {
            (form.at + 1).min(blocks.len() - 1)
        } else {
            form.at.saturating_sub(1)
        };
        form.scroll
            .scroll_to_item(blocks[form.at].saturating_sub(3), ScrollStrategy::Top);
        cx.notify();
    }

    /// 長行左右移動。
    pub fn pan_difference(&mut self, right: bool, cx: &mut Context<Self>) {
        if let Some(ToolDialog::Diff(form)) = self.tool_dialog() {
            form.shift = if right {
                form.shift + 40
            } else {
                form.shift.saturating_sub(40)
            };
            cx.notify();
        }
    }

    // ---- 圖片 ----

    fn open_images(
        &mut self,
        pane: u64,
        items: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        let quality = self.dialog_input(
            fm_core::t!(app_tools::image::quality_hint),
            "90",
            window,
            cx,
        );
        let percent = self.dialog_input(fm_core::t!(app_tools::image::percent), "50", window, cx);
        let width = self.dialog_input(fm_core::t!(app_tools::image::width_hint), "", window, cx);
        let height = self.dialog_input(fm_core::t!(app_tools::image::height_hint), "", window, cx);
        let typed = [&quality, &percent, &width, &height]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |main, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        if let Some(ToolDialog::Images(form)) = main.tool_dialog() {
                            form.error = None;
                        }
                        cx.notify();
                    }
                })
            })
            .collect();
        let form = ImageForm {
            pane,
            items,
            format: None,
            mode: ResizeMode::Keep,
            quality,
            percent,
            width,
            height,
            turn: Turn::None,
            flip_horizontal: false,
            flip_vertical: false,
            error: None,
            _typed: typed,
        };
        self.show_tool(ToolDialog::Images(Box::new(form)), window, cx);
    }

    pub fn edit_images(&mut self, change: impl FnOnce(&mut ImageForm), cx: &mut Context<Self>) {
        if let Some(ToolDialog::Images(form)) = self.tool_dialog() {
            change(form);
            form.error = None;
            cx.notify();
        }
    }

    pub fn confirm_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Tool(ToolDialog::Images(form))) = &self.files.dialog else {
            return;
        };
        let read = |input: &Entity<InputState>| input.read(cx).value();
        let quality = if form.writes_jpeg() {
            number(&read(&form.quality), 1..=100)
        } else {
            Ok(None)
        };
        let edit = quality
            .map_err(|()| fm_core::t!(app_tools::image::bad_quality))
            .and_then(|quality| {
                let resize = match form.mode {
                    ResizeMode::Keep => Resize::Keep,
                    ResizeMode::Percent => match number(&read(&form.percent), 1..=u32::MAX) {
                        Ok(Some(p)) => Resize::Percent(p),
                        _ => return Err(fm_core::t!(app_tools::image::bad_percent)),
                    },
                    ResizeMode::Fit => match (
                        number(&read(&form.width), 1..=u32::MAX),
                        number(&read(&form.height), 1..=u32::MAX),
                    ) {
                        (Ok(None), Ok(None)) => {
                            return Err(fm_core::t!(app_tools::image::need_side));
                        }
                        (Ok(width), Ok(height)) => Resize::Fit { width, height },
                        _ => return Err(fm_core::t!(app_tools::image::bad_size)),
                    },
                };
                Ok(ImageEdit {
                    format: form.format,
                    quality: quality.map_or(90, |q| q as u8),
                    resize,
                    turn: form.turn,
                    flip_horizontal: form.flip_horizontal,
                    flip_vertical: form.flip_vertical,
                })
            });
        let (pane, items) = (form.pane, form.items.clone());
        match edit {
            Ok(edit) => self.submit_make(pane, Make::Images { items, edit }, window, cx),
            Err(why) => self.edit_error(why, cx),
        }
    }

    fn edit_error(&mut self, why: &'static str, cx: &mut Context<Self>) {
        if let Some(ToolDialog::Images(form)) = self.tool_dialog() {
            form.error = Some(why);
            cx.notify();
        }
    }

    // ---- 編碼 ----

    fn preview_task(
        &mut self,
        id: u64,
        item: PathBuf,
        from: Option<TextEncoding>,
        to: TextEncoding,
        newline: Newline,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        let receiver = self.tools.as_ref()?.text_preview(item, from, to, newline);
        Some(self.listen(
            id,
            receiver,
            |tool, event| {
                if let ToolDialog::Encode(form) = tool {
                    form.state = match event {
                        ToolEvent::Progress(p) => Load::Working(p),
                        ToolEvent::Done(preview) => Load::Ready(preview),
                        ToolEvent::Failed(why) => Load::Failed(why.into()),
                    };
                }
            },
            cx,
        ))
    }

    fn open_encode(
        &mut self,
        pane: u64,
        item: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_tool();
        let (to, newline) = (TextEncoding::Utf8, Newline::Keep);
        let Some(task) = self.preview_task(id, item.clone(), None, to, newline, cx) else {
            return;
        };
        let form = EncodeForm {
            id,
            pane,
            item,
            from: None,
            to,
            newline,
            state: Load::waiting(),
            _task: task,
        };
        self.show_tool(ToolDialog::Encode(Box::new(form)), window, cx);
    }

    /// 改了任何一個選項就重新預覽。
    pub fn set_text_options(
        &mut self,
        change: impl FnOnce(&mut Option<TextEncoding>, &mut TextEncoding, &mut Newline),
        cx: &mut Context<Self>,
    ) {
        let Some(ToolDialog::Encode(form)) = self.tool_dialog() else {
            return;
        };
        let (mut from, mut to, mut newline) = (form.from, form.to, form.newline);
        change(&mut from, &mut to, &mut newline);
        if (from, to, newline) == (form.from, form.to, form.newline) {
            return;
        }
        let item = form.item.clone();
        let id = self.next_tool();
        let Some(task) = self.preview_task(id, item, from, to, newline, cx) else {
            return;
        };
        if let Some(ToolDialog::Encode(form)) = self.tool_dialog() {
            (form.from, form.to, form.newline) = (from, to, newline);
            form.id = id;
            form.state = Load::waiting();
            form._task = task;
        }
        cx.notify();
    }

    pub fn confirm_encode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ToolDialog::Encode(form)) = self.tool_dialog() else {
            return;
        };
        // 預覽出來才能存：轉不過去的字要先讓使用者看到。
        let Load::Ready(preview) = &form.state else {
            return;
        };
        let make = Make::Text {
            item: form.item.clone(),
            from: preview.from,
            to: form.to,
            newline: form.newline,
        };
        let pane = form.pane;
        self.submit_make(pane, make, window, cx);
    }

    // ---- 分割與合併 ----

    fn open_split(
        &mut self,
        pane: u64,
        item: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listing = self.ws.pane_by_id(pane).map(|p| &p.listing);
        let size = listing
            .and_then(|l| {
                (0..l.len())
                    .filter_map(|row| l.entry(row))
                    .find(|e| e.location == item)
            })
            .and_then(|e| e.size)
            .unwrap_or(0);
        let custom = self.dialog_input("MB", "50", window, cx);
        let typed = cx.subscribe(&custom, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        // 預設挑分得出兩片以上裡最大的那個常用大小。
        let preset = SPLIT_SIZES
            .iter()
            .take(3)
            .rposition(|(_, bytes)| *bytes < size)
            .or((size > 0).then_some(0))
            .filter(|&at| SPLIT_SIZES[at].1 < size);
        let form = SplitForm {
            pane,
            item,
            size,
            preset,
            custom,
            _typed: typed,
        };
        self.show_tool(ToolDialog::Split(Box::new(form)), window, cx);
    }

    pub fn set_split_size(&mut self, preset: Option<usize>, cx: &mut Context<Self>) {
        if let Some(ToolDialog::Split(form)) = self.tool_dialog() {
            form.preset = preset;
            cx.notify();
        }
    }

    pub fn confirm_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Tool(ToolDialog::Split(form))) = &self.files.dialog else {
            return;
        };
        let typed = form.custom.read(cx).value();
        let Some(part_size) = form.part_size(&typed).filter(|&p| p < form.size) else {
            return;
        };
        let make = Make::Split {
            item: form.item.clone(),
            part_size,
        };
        let pane = form.pane;
        self.submit_make(pane, make, window, cx);
    }

    fn open_join(&mut self, pane: u64, item: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        let id = self.next_tool();
        let task = self.listen(
            id,
            tools.join_plan(item.clone()),
            |tool, event| {
                if let ToolDialog::Join(form) = tool {
                    form.state = match event {
                        ToolEvent::Progress(p) => Load::Working(p),
                        ToolEvent::Done(plan) => Load::Ready(plan),
                        ToolEvent::Failed(why) => Load::Failed(why.into()),
                    };
                }
            },
            cx,
        );
        let form = JoinForm {
            id,
            pane,
            first: item,
            state: Load::waiting(),
            _task: task,
        };
        self.show_tool(ToolDialog::Join(Box::new(form)), window, cx);
    }

    pub fn confirm_join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ToolDialog::Join(form)) = self.tool_dialog() else {
            return;
        };
        let Load::Ready(plan) = &form.state else {
            return;
        };
        if !plan.missing.is_empty() {
            return;
        }
        let make = Make::Join {
            first: plan.first.clone(),
        };
        let pane = form.pane;
        self.submit_make(pane, make, window, cx);
    }
}

/// 視窗標題用的兩邊名稱。
pub fn pair_title(left: &Path, right: &Path) -> String {
    format!("{} ↔ {}", file_name(left), file_name(right))
}

impl Main {
    /// 換語言時重取工具這一區快取住的字。
    pub(crate) fn relabel_tools(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // 側欄常用位置的名稱、新增選單的類型名稱是問回來存著的：重問一次。
        self.load_places(cx);
        if std::mem::take(&mut self.new_types_asked) {
            self.load_new_types(cx);
        }
    }
}
