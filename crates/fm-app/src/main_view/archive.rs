//! 壓縮、解壓、ISO：選單按下之後的事，以及它們的視窗。
//!
//! 解壓與壓縮走一般檔案動作那條路（`jobs.rs`）；這裡只管開頭（問密碼、問位置、問格式）
//! 與引擎要使用者回答的事。掛載與退出不改任何檔案，不進工作列。

use fm_core::t;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use fm_core::ai_job::AiTicket;
use fm_core::api::{Location, Reply};
use fm_core::archive::{
    ArchiveStamp, Compress, Extract, ExtractMode, Level, Listing, NameEncoding, Need, PackFormat,
    Release, Secret, archive_changed,
};
use fm_core::fileops::{self, file_name};
use fm_core::format::error_text;
use fm_core::ops::{Request, Target};
use fm_core::path;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::jobs::Op;
use super::menu::{ArchiveItem, ArchiveRequest};
use super::{Dialog, Main};

/// 「各自解壓縮」還沒輪到的那些。一個解完（或被擋下）才開始下一個。
pub(crate) struct Chain {
    pane: u64,
    rest: VecDeque<PathBuf>,
    into: PathBuf,
    mode: ExtractMode,
    /// 上一個成功的密碼，下一個先試它。
    pub(crate) password: Option<Secret>,
}

/// 解壓要密碼。
pub struct PasswordForm {
    pub(crate) op: Op,
    /// 使用者剛輸入的不對。
    pub wrong: bool,
    pub name: String,
    pub input: Entity<InputState>,
    _typed: Subscription,
}

/// 解開後太大或太多，開始前先問。
pub struct LargeForm {
    pub(crate) op: Op,
    pub need: Need,
}

/// 解到一半超過上限。
pub struct JobAsk {
    pub key: u64,
    pub need: Need,
}

/// 「解壓縮到 ▸ 選擇位置…」。
pub struct WhereForm {
    pane: u64,
    pub archive: PathBuf,
    pub place: Entity<InputState>,
    pub error: Option<SharedString>,
    _typed: Subscription,
}

/// 「壓縮…」。
pub struct PackForm {
    pane: u64,
    items: Vec<Target>,
    pub format: PackFormat,
    pub level: Level,
    /// 裝了 WinRAR。
    pub rar: bool,
    pub name: Entity<InputState>,
    pub place: Entity<InputState>,
    pub password: Entity<InputState>,
    pub confirm: Entity<InputState>,
    pub error: Option<SharedString>,
    _typed: Vec<Subscription>,
}

/// 「看內容」裡的一個項目。
pub struct Node {
    pub name: String,
    /// 用 `/` 分隔；最上層是空字串。
    pub path: String,
    pub folder: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub encrypted: bool,
    pub problem: Option<String>,
    /// 解這一項要帶哪些編號（資料夾含裡面全部）。
    ids: Vec<u32>,
    children: Vec<usize>,
    /// 過濾與排序用。
    lower: String,
}

/// 整份清單排成資料夾樹；第 0 個是最上層。
pub struct Tree {
    pub nodes: Vec<Node>,
}

impl Tree {
    pub fn build(listing: &Listing) -> Self {
        let mut nodes = vec![Node::new(String::new(), String::new(), true)];
        let mut folders: HashMap<String, usize> = HashMap::new();
        for entry in &listing.entries {
            // 名稱不安全的照原樣列在最上層，只能看。
            if let Some(problem) = &entry.problem {
                let at = nodes.len();
                let mut node = Node::new(entry.path.clone(), entry.path.clone(), entry.folder);
                node.problem = Some(problem.clone());
                node.size = entry.size;
                node.modified = entry.modified;
                nodes.push(node);
                nodes[0].children.push(at);
                continue;
            }
            let mut parent = 0;
            let mut chain = Vec::new();
            let mut end = 0;
            let parts: Vec<&str> = entry.path.split('/').collect();
            for (depth, part) in parts.iter().enumerate() {
                end += part.len() + usize::from(depth > 0);
                let prefix = &entry.path[..end];
                let folder = entry.folder || depth + 1 < parts.len();
                let known = folder.then(|| folders.get(prefix).copied()).flatten();
                let at = known.unwrap_or_else(|| {
                    let at = nodes.len();
                    nodes.push(Node::new((*part).to_owned(), prefix.to_owned(), folder));
                    nodes[parent].children.push(at);
                    if folder {
                        folders.insert(prefix.to_owned(), at);
                    }
                    at
                });
                chain.push(at);
                parent = at;
            }
            for &at in &chain {
                nodes[at].ids.push(entry.index);
            }
            let leaf = &mut nodes[parent];
            leaf.modified = entry.modified;
            leaf.encrypted = entry.encrypted;
            if !entry.folder {
                leaf.size = entry.size;
            }
        }
        let order: Vec<(bool, String)> =
            nodes.iter().map(|n| (!n.folder, n.lower.clone())).collect();
        for node in &mut nodes {
            node.children.sort_by(|&a, &b| order[a].cmp(&order[b]));
        }
        Self { nodes }
    }
}

impl Node {
    fn new(name: String, path: String, folder: bool) -> Self {
        Self {
            lower: name.to_lowercase(),
            name,
            path,
            folder,
            size: None,
            modified: None,
            encrypted: false,
            problem: None,
            ids: Vec::new(),
            children: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowseState {
    Loading,
    /// 要先輸入密碼。
    Password {
        wrong: bool,
    },
    Failed(SharedString),
    Ready,
}

/// 「看內容」視窗。
pub struct BrowseForm {
    id: u64,
    pane: u64,
    pub archive: PathBuf,
    /// 選取的項目解到哪裡。
    pub into: Option<PathBuf>,
    pub state: BrowseState,
    pub tree: Arc<Tree>,
    /// 現在在看哪個資料夾。
    pub folder: usize,
    folders_above: Vec<usize>,
    /// 過濾後列出來的項目。
    pub rows: Vec<usize>,
    pub selected: HashSet<usize>,
    pub cursor: usize,
    anchor: usize,
    pub encoding: NameEncoding,
    /// 實際用的編碼。
    pub used: NameEncoding,
    pub legacy_names: bool,
    /// 超過上限只列到一部分。
    pub partial: bool,
    password: Option<Secret>,
    stamp: Option<ArchiveStamp>,
    allow_large: bool,
    pub filter: Entity<InputState>,
    pub secret: Entity<InputState>,
    pub list: FocusHandle,
    pub scroll: UniformListScrollHandle,
    _typed: Vec<Subscription>,
    _task: Option<Task<()>>,
}

impl PackForm {
    /// 要壓幾個項目。
    pub(crate) fn count(&self) -> usize {
        self.items.len()
    }
}

impl BrowseForm {
    fn refilter(&mut self, needle: &str) {
        let needle = needle.to_lowercase();
        self.rows = self.tree.nodes[self.folder]
            .children
            .iter()
            .copied()
            .filter(|&at| needle.is_empty() || self.tree.nodes[at].lower.contains(&needle))
            .collect();
        // 看不到的不算選著。
        let shown: HashSet<usize> = self.rows.iter().copied().collect();
        self.selected.retain(|at| shown.contains(at));
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        self.anchor = self.cursor;
    }

    /// 選著的項目要帶的編號。
    fn chosen(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self
            .selected
            .iter()
            .flat_map(|&at| &self.tree.nodes[at].ids)
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// 清單上按一下時的修飾鍵。
#[derive(Clone, Copy)]
pub(crate) enum Pick {
    Only,
    Toggle,
    Range,
}

impl Dialog {
    /// 打開時游標要在哪個框。
    pub(crate) fn first_input(&self) -> Option<Entity<InputState>> {
        match self {
            Dialog::Password(form) => Some(form.input.clone()),
            Dialog::AiPassword(form) => Some(form.input.clone()),
            // 詢問可能排隊、晚一點才跳出來，跳出來時一樣先到第一個打字框。
            Dialog::Ask(form) => form.inputs.first().cloned(),
            Dialog::Where(form) => Some(form.place.clone()),
            Dialog::Pack(form) => Some(form.name.clone()),
            Dialog::Tool(tool) => tool.first_input(),
            Dialog::Command(form) => Some(form.name.clone()),
            Dialog::Quick(form) => Some(form.input.clone()),
            Dialog::Browse(form) => match form.state {
                BrowseState::Password { .. } => Some(form.secret.clone()),
                _ => None,
            },
            _ => None,
        }
    }
}

/// 密碼裡有英數與一般符號以外的字。
pub(crate) fn unusual_password(text: &str) -> bool {
    !text.is_ascii()
}

impl BrowseForm {
    /// 密碼框與記住的密碼都清掉。
    pub(crate) fn wipe(&mut self, window: &mut Window, cx: &mut Context<Main>) {
        self.password = None;
        Main::take_secret(&self.secret, window, cx);
    }
}

impl Main {
    pub(crate) fn run_archive(
        &mut self,
        request: ArchiveRequest,
        targets: Vec<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ArchiveItem::*;
        let ArchiveRequest {
            item,
            pane,
            sources,
            folder,
            other,
            name,
        } = request;
        let Some(first) = sources.first().cloned() else {
            return;
        };
        match item {
            ExtractSmart | ExtractEach => {
                self.start_extract(pane, sources, folder, ExtractMode::Smart, window, cx)
            }
            ExtractHere => self.start_extract(pane, sources, folder, ExtractMode::Here, window, cx),
            ExtractNamed | UnpackIso => {
                self.start_extract(pane, sources, folder, ExtractMode::NewFolder, window, cx)
            }
            ExtractOther => {
                self.start_extract(pane, sources, other, ExtractMode::Smart, window, cx)
            }
            ExtractChoose => self.ask_where(pane, first, folder, window, cx),
            Browse => self.browse(pane, first, folder, window, cx),
            CompressNamed => {
                if let Some(into) = folder
                    && self.ready(cx).is_some()
                {
                    let compress = Compress {
                        items: targets,
                        into,
                        name: format!("{name}.zip").into(),
                        format: PackFormat::Zip,
                        level: Level::Normal,
                        password: None,
                        replace: false,
                    };
                    let op = self.new_op(pane, Request::Compress(compress));
                    self.submit(op, window, cx);
                }
            }
            CompressAsk => {
                if let Some(into) = folder
                    && self.ready(cx).is_some()
                {
                    self.ask_pack(pane, targets, &name, &into, window, cx);
                }
            }
            Mount | OpenDisc => self.mount(first, window, cx),
            Eject => self.eject(first, None, window, cx),
        }
    }

    /// 這個 ISO 是不是已經掛著（選單開著時在背景查）。
    pub(crate) fn iso_mounted(&self, iso: &Path) -> Option<Reply<Option<PathBuf>>> {
        Some(self.discs.as_ref()?.mounted(iso))
    }

    // ---- 解壓 ----

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_extract(
        &mut self,
        pane: u64,
        sources: Vec<PathBuf>,
        into: Option<PathBuf>,
        mode: ExtractMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(into) = into else {
            return;
        };
        if self.ready(cx).is_none() {
            return;
        }
        let chain = Chain {
            pane,
            rest: sources.into(),
            into,
            mode,
            password: None,
        };
        self.extract_next(Some(Box::new(chain)), window, cx);
    }

    /// 開始下一個要解的。
    pub(crate) fn extract_next(
        &mut self,
        chain: Option<Box<Chain>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut chain) = chain else {
            return;
        };
        if self.files.stopping {
            return;
        }
        let Some(archive) = chain.rest.pop_front() else {
            return;
        };
        let mut extract = Extract::new(archive, chain.into.clone());
        extract.mode = chain.mode;
        extract.passwords = chain.password.iter().cloned().collect();
        let mut op = self.new_op(chain.pane, Request::Extract(extract));
        op.chain = Some(chain);
        self.submit(op, window, cx);
    }

    /// 這一批不做了：說還有幾個沒解。
    pub(crate) fn drop_chain(&mut self, chain: Option<Box<Chain>>) {
        if let Some(chain) = chain
            && !chain.rest.is_empty()
        {
            let text = t!(app_archive::chain_left(chain.rest.len()));
            self.notice = Some(text.into());
        }
    }

    /// 檢查結果說要先問：密碼，或超過上限。
    pub(crate) fn ask_need(
        &mut self,
        op: Op,
        need: Need,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Request::Extract(extract) = &op.request else {
            return self.abandon(op);
        };
        let dialog = match need {
            Need::Password { wrong } => {
                let name = file_name(&extract.archive);
                let input = self.secret_input(t!(app_archive::password), window, cx);
                let typed = cx.subscribe_in(&input, window, |m, _, event, w, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        m.confirm_password(w, cx);
                    }
                });
                Dialog::Password(Box::new(PasswordForm {
                    // 上一個壓縮檔的密碼對不上不算使用者打錯。
                    wrong: wrong && op.typed,
                    op,
                    name,
                    input,
                    _typed: typed,
                }))
            }
            need => Dialog::Large(Box::new(LargeForm { op, need })),
        };
        self.show_dialog(dialog, window, cx);
    }

    pub(crate) fn secret_input(
        &mut self,
        hint: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = self.dialog_input(hint, "", window, cx);
        input.update(cx, |input, cx| input.set_masked(true, window, cx));
        input
    }

    /// 讀出打好的密碼並把框清掉。
    pub(crate) fn take_secret(
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Secret {
        let secret = Secret::new(input.read(cx).value().to_string());
        input.update(cx, |input, cx| input.set_value("", window, cx));
        secret
    }

    pub fn confirm_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Password(form)) = &self.files.dialog else {
            return;
        };
        if form.input.read(cx).value().is_empty() {
            return;
        }
        let Some(Dialog::Password(form)) = self.end_dialog(window, cx) else {
            return;
        };
        let secret = Self::take_secret(&form.input, window, cx);
        let mut op = form.op;
        op.typed = true;
        if let Request::Extract(extract) = &mut op.request {
            extract.passwords.insert(0, secret);
        }
        self.submit(op, window, cx);
    }

    pub fn confirm_large(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::Large(_))) {
            return;
        }
        let Some(Dialog::Large(form)) = self.end_dialog(window, cx) else {
            return;
        };
        let mut op = form.op;
        if let Request::Extract(extract) = &mut op.request {
            extract.allow_large = true;
        }
        self.submit(op, window, cx);
    }

    /// 解到一半的詢問：`go` 是繼續。
    pub fn answer_job(&mut self, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::JobAsk(_))) {
            return;
        }
        if let Some(Dialog::JobAsk(ask)) = self.end_dialog(window, cx)
            && let Some(running) = self.running_mut(ask.key)
        {
            if go && let Some(ai) = &running.op.ai {
                ai.ticket.confirm();
            }
            running.answer(go);
        }
    }

    /// 那件工作結束或取消了：它的詢問收掉。
    pub(crate) fn drop_job_ask(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let mine = |d: &Dialog| matches!(d, Dialog::JobAsk(ask) if ask.key == key);
        self.files.waiting.retain(|d| !mine(d));
        if self.files.dialog.as_ref().is_some_and(mine) {
            self.end_dialog(window, cx);
        }
    }

    // ---- 選位置 ----

    fn ask_where(
        &mut self,
        pane: u64,
        archive: PathBuf,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ready(cx).is_none() {
            return;
        }
        let start = folder.map(|f| f.to_string_lossy().into_owned());
        let start = start.unwrap_or_default();
        let place = self.dialog_input(t!(app_archive::where_hint), &start, window, cx);
        let typed = cx.subscribe_in(&place, window, |m, _, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                m.confirm_where(w, cx);
            }
        });
        let form = WhereForm {
            pane,
            archive,
            place,
            error: None,
            _typed: typed,
        };
        self.show_dialog(Dialog::Where(Box::new(form)), window, cx);
    }

    fn folder_typed(&self, input: &Entity<InputState>, cx: &App) -> Option<PathBuf> {
        let text = input.read(cx).value();
        match path::parse(text.trim(), |name| std::env::var(name).ok()) {
            Ok(Location::Folder(folder)) => Some(folder),
            _ => None,
        }
    }

    pub fn confirm_where(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Where(form)) = &self.files.dialog else {
            return;
        };
        let Some(into) = self.folder_typed(&form.place, cx) else {
            if let Some(Dialog::Where(form)) = &mut self.files.dialog {
                form.error = Some(t!(app_archive::need_folder).into());
                cx.notify();
            }
            return;
        };
        let Some(Dialog::Where(form)) = self.end_dialog(window, cx) else {
            return;
        };
        let chain = Chain {
            pane: form.pane,
            rest: [form.archive].into(),
            into,
            mode: ExtractMode::Smart,
            password: None,
        };
        self.extract_next(Some(Box::new(chain)), window, cx);
    }

    /// 「瀏覽…」：Windows 的選資料夾視窗。
    pub fn pick_folder(
        &mut self,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(found))) = picked.await
                && let Some(folder) = found.first()
            {
                let text = folder.to_string_lossy().into_owned();
                let _ = input.update_in(cx, |input, window, cx| input.set_value(text, window, cx));
            }
        })
        .detach();
    }

    // ---- 壓縮 ----

    fn ask_pack(
        &mut self,
        pane: u64,
        items: Vec<Target>,
        stem: &str,
        into: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.dialog_input(
            t!(app_archive::file_name),
            &format!("{stem}.zip"),
            window,
            cx,
        );
        let place = self.dialog_input(
            t!(app_archive::put_hint),
            &into.to_string_lossy(),
            window,
            cx,
        );
        let password = self.secret_input(t!(app_archive::no_password_hint), window, cx);
        let confirm = self.secret_input(t!(app_archive::again_hint), window, cx);
        let typed = [&name, &place, &password, &confirm]
            .map(|input| {
                cx.subscribe_in(input, window, |m, _, event, w, cx| match event {
                    InputEvent::PressEnter { .. } => m.confirm_pack(w, cx),
                    InputEvent::Change => {
                        if let Some(Dialog::Pack(form)) = &mut m.files.dialog {
                            form.error = None;
                        }
                        cx.notify();
                    }
                    _ => {}
                })
            })
            .into();
        let form = PackForm {
            pane,
            items,
            format: PackFormat::Zip,
            level: Level::Normal,
            rar: false,
            name,
            place,
            password,
            confirm,
            error: None,
            _typed: typed,
        };
        let input = form.name.clone();
        self.show_dialog(Dialog::Pack(Box::new(form)), window, cx);
        if let Some(archives) = self.archives.clone() {
            cx.spawn(async move |this, cx| {
                let rar = cx
                    .background_executor()
                    .spawn(async move { archives.rar_available() })
                    .await;
                let _ = this.update(cx, |main, cx| {
                    for dialog in main.files.dialog.iter_mut().chain(&mut main.files.waiting) {
                        if let Dialog::Pack(form) = dialog
                            && form.name == input
                        {
                            form.rar = rar;
                            cx.notify();
                            break;
                        }
                    }
                });
            })
            .detach();
        }
    }

    /// 換格式時檔名的副檔名跟著換。
    pub fn set_pack_format(
        &mut self,
        format: PackFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Dialog::Pack(form)) = &mut self.files.dialog else {
            return;
        };
        let old = format!(".{}", form.format.extension());
        form.format = format;
        form.error = None;
        let name = form.name.clone();
        let text = name.read(cx).value().to_string();
        let cut = text.len().wrapping_sub(old.len());
        let stem = match text.get(cut..) {
            Some(tail) if tail.eq_ignore_ascii_case(&old) => &text[..cut],
            _ => &text,
        };
        let text = format!("{stem}.{}", format.extension());
        name.update(cx, |input, cx| input.set_value(text, window, cx));
        cx.notify();
    }

    pub fn set_pack_level(&mut self, level: Level, cx: &mut Context<Self>) {
        if let Some(Dialog::Pack(form)) = &mut self.files.dialog {
            form.level = level;
            cx.notify();
        }
    }

    /// 現在填的東西能不能壓；不能就說為什麼。
    fn pack_request(&self, form: &PackForm, cx: &App) -> Result<Compress, &'static str> {
        let typed = form.name.read(cx).value();
        let typed = typed.trim();
        if typed.is_empty() {
            return Err(t!(app_archive::need_name));
        }
        if typed.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c)) {
            return Err(t!(app_archive::bad_name_chars));
        }
        let suffix = format!(".{}", form.format.extension());
        let name: OsString = if typed.to_lowercase().ends_with(&suffix) {
            typed.into()
        } else {
            format!("{typed}{suffix}").into()
        };
        let into = self
            .folder_typed(&form.place, cx)
            .ok_or(t!(app_archive::need_folder))?;
        let mut password = None;
        if form.format.takes_password() {
            let first = form.password.read(cx).value();
            let second = form.confirm.read(cx).value();
            if first != second {
                return Err(t!(app_archive::passwords_differ));
            }
            if !first.is_empty() {
                password = Some(Secret::new(first.to_string()));
            }
        }
        Ok(Compress {
            items: form.items.clone(),
            into,
            name,
            format: form.format,
            level: form.level,
            password,
            replace: false,
        })
    }

    pub fn confirm_pack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Pack(form)) = &self.files.dialog else {
            return;
        };
        let compress = match self.pack_request(form, cx) {
            Ok(compress) => compress,
            Err(why) => {
                if let Some(Dialog::Pack(form)) = &mut self.files.dialog {
                    form.error = Some(why.into());
                    cx.notify();
                }
                return;
            }
        };
        let Some(Dialog::Pack(form)) = self.end_dialog(window, cx) else {
            return;
        };
        Self::take_secret(&form.password, window, cx);
        Self::take_secret(&form.confirm, window, cx);
        if self.ready(cx).is_none() {
            return;
        }
        let op = self.new_op(form.pane, Request::Compress(compress));
        self.submit(op, window, cx);
    }

    // ---- 看內容 ----

    fn browse(
        &mut self,
        pane: u64,
        archive: PathBuf,
        into: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.next_key += 1;
        let id = self.files.next_key;
        let filter = self.dialog_input(t!(app_archive::filter), "", window, cx);
        let secret = self.secret_input(t!(app_archive::password), window, cx);
        let typed = vec![
            cx.subscribe_in(&filter, window, |m, input, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let needle = input.read(cx).value();
                    if let Some(Dialog::Browse(form)) = &mut m.files.dialog {
                        form.refilter(&needle);
                        form.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    }
                    cx.notify();
                }
            }),
            cx.subscribe_in(&secret, window, |m, _, event, w, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    m.browse_password(w, cx);
                }
            }),
        ];
        let form = BrowseForm {
            id,
            pane,
            archive,
            into,
            state: BrowseState::Loading,
            tree: Arc::new(Tree {
                nodes: vec![Node::new(String::new(), String::new(), true)],
            }),
            folder: 0,
            folders_above: Vec::new(),
            rows: Vec::new(),
            selected: HashSet::new(),
            cursor: 0,
            anchor: 0,
            encoding: NameEncoding::Auto,
            used: NameEncoding::Auto,
            legacy_names: false,
            partial: false,
            password: None,
            stamp: None,
            allow_large: false,
            filter,
            secret,
            list: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            _typed: typed,
            _task: None,
        };
        self.show_dialog(Dialog::Browse(Box::new(form)), window, cx);
        self.load_listing(window, cx);
    }

    /// 照目前的密碼與編碼列一次。換掉舊的工作就是取消它。
    fn load_listing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(archives) = self.archives.clone() else {
            return;
        };
        let Some(Dialog::Browse(form)) = &mut self.files.dialog else {
            return;
        };
        let id = form.id;
        let passwords = form.password.iter().cloned().collect();
        let reply = archives.list(&form.archive, passwords, form.encoding, form.allow_large);
        form.state = BrowseState::Loading;
        form._task = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = reply.recv().await else {
                return;
            };
            // 十萬個項目排成樹不在畫面的執行緒做。
            let result = cx
                .background_executor()
                .spawn(async move { result.map(|listing| (Tree::build(&listing), listing)) })
                .await;
            let _ = this.update_in(cx, |main, window, cx| main.listed(id, result, window, cx));
        }));
        cx.notify();
    }

    fn listed(
        &mut self,
        id: u64,
        result: Result<(Tree, Listing), fm_core::api::FmError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.files.dialog.iter_mut().chain(&mut self.files.waiting);
        let mut focus = None;
        for dialog in shown {
            let Dialog::Browse(form) = dialog else {
                continue;
            };
            if form.id != id {
                continue;
            }
            match result {
                Err(error) => {
                    form.password = None;
                    form.state = BrowseState::Failed(error_text(&error).into());
                }
                Ok((tree, listing)) => {
                    if form.stamp.is_some() && form.stamp != listing.stamp {
                        form.password = None;
                        form.state = BrowseState::Failed(archive_changed().into());
                        break;
                    }
                    form.stamp = listing.stamp;
                    form.tree = Arc::new(tree);
                    form.folder = 0;
                    form.folders_above.clear();
                    form.selected.clear();
                    form.cursor = 0;
                    form.used = listing.encoding;
                    form.legacy_names |= listing.legacy_names;
                    form.partial = matches!(
                        listing.need,
                        Some(Need::TooMany { .. } | Need::HighRatio { .. })
                    );
                    let locked = listing.entries.iter().any(|e| e.encrypted);
                    form.state = match listing.need {
                        Some(Need::Password { wrong }) => {
                            form.password = None;
                            BrowseState::Password { wrong }
                        }
                        // 檔名看得到但內容加密：先問密碼。
                        _ if locked && form.password.is_none() => {
                            BrowseState::Password { wrong: false }
                        }
                        _ => {
                            if !form.partial && listing.password.is_none() {
                                form.password = None;
                            }
                            BrowseState::Ready
                        }
                    };
                    let needle = form.filter.read(cx).value();
                    form.refilter(&needle);
                    focus = Some(match form.state {
                        BrowseState::Password { .. } => form.secret.focus_handle(cx),
                        _ => form.list.clone(),
                    });
                }
            }
            break;
        }
        // 只在「看內容」是眼前這個視窗時搬焦點。
        if let Some(focus) = focus
            && matches!(&self.files.dialog, Some(Dialog::Browse(form)) if form.id == id)
            && !self.typing_in_filter(window, cx)
        {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn typing_in_filter(&self, window: &Window, cx: &App) -> bool {
        matches!(&self.files.dialog, Some(Dialog::Browse(form))
            if form.filter.focus_handle(cx).is_focused(window))
    }

    pub fn browse_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Browse(form)) = &self.files.dialog else {
            return;
        };
        if form.secret.read(cx).value().is_empty() {
            return;
        }
        let input = form.secret.clone();
        let secret = Self::take_secret(&input, window, cx);
        if let Some(Dialog::Browse(form)) = &mut self.files.dialog {
            form.password = Some(secret);
        }
        self.files.dialog_focus.focus(window, cx);
        self.load_listing(window, cx);
    }

    pub fn browse_encoding(
        &mut self,
        encoding: NameEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Dialog::Browse(form)) = &mut self.files.dialog {
            form.encoding = encoding;
            self.load_listing(window, cx);
        }
    }

    pub fn browse_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Browse(form)) = &mut self.files.dialog {
            form.allow_large = true;
            self.load_listing(window, cx);
        }
    }

    /// 進資料夾。
    pub fn browse_enter(&mut self, node: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Browse(form)) = &mut self.files.dialog else {
            return;
        };
        if !form.tree.nodes.get(node).is_some_and(|n| n.folder) || node == 0 {
            return;
        }
        form.folders_above.push(form.folder);
        form.folder = node;
        form.selected.clear();
        form.cursor = 0;
        let (filter, list) = (form.filter.clone(), form.list.clone());
        filter.update(cx, |input, cx| input.set_value("", window, cx));
        if let Some(Dialog::Browse(form)) = &mut self.files.dialog {
            form.refilter("");
            form.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        list.focus(window, cx);
        cx.notify();
    }

    /// 回上層；游標停在剛才那個資料夾。
    pub fn browse_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Browse(form)) = &mut self.files.dialog else {
            return;
        };
        let Some(above) = form.folders_above.pop() else {
            return;
        };
        let was = std::mem::replace(&mut form.folder, above);
        form.selected.clear();
        let (filter, list) = (form.filter.clone(), form.list.clone());
        filter.update(cx, |input, cx| input.set_value("", window, cx));
        if let Some(Dialog::Browse(form)) = &mut self.files.dialog {
            form.refilter("");
            form.cursor = form.rows.iter().position(|&n| n == was).unwrap_or(0);
            form.anchor = form.cursor;
            form.selected.extend(form.rows.get(form.cursor));
            form.scroll
                .scroll_to_item(form.cursor, ScrollStrategy::Center);
        }
        list.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn browse_pick(&mut self, row: usize, pick: Pick, cx: &mut Context<Self>) {
        let Some(Dialog::Browse(form)) = &mut self.files.dialog else {
            return;
        };
        let Some(&node) = form.rows.get(row) else {
            return;
        };
        let usable = |n: &usize| form.tree.nodes[*n].problem.is_none();
        match pick {
            Pick::Only => {
                form.selected.clear();
                form.selected.extend(Some(node).filter(usable));
                form.anchor = row;
            }
            Pick::Toggle => {
                if !form.selected.remove(&node) {
                    form.selected.extend(Some(node).filter(usable));
                }
                form.anchor = row;
            }
            Pick::Range => {
                let (from, to) = (form.anchor.min(row), form.anchor.max(row));
                let range: Vec<usize> = form.rows[from..=to]
                    .iter()
                    .copied()
                    .filter(usable)
                    .collect();
                form.selected = range.into_iter().collect();
            }
        }
        form.cursor = row;
        cx.notify();
    }

    /// 鍵盤移游標。
    pub(crate) fn browse_move(&mut self, step: isize, extend: bool, cx: &mut Context<Self>) {
        let Some(Dialog::Browse(form)) = &mut self.files.dialog else {
            return;
        };
        if form.rows.is_empty() {
            return;
        }
        let last = form.rows.len() - 1;
        let start = if form.selected.is_empty() && !extend && step.abs_diff(0) == 1 {
            form.cursor
        } else {
            form.cursor.saturating_add_signed(step).min(last)
        };
        let usable = |row: &usize| form.tree.nodes[form.rows[*row]].problem.is_none();
        let row = match step {
            isize::MAX => (0..=start).rev().find(usable),
            isize::MIN => (start..=last).find(usable),
            step if step < 0 => (0..=start).rev().find(usable),
            _ => (start..=last).find(usable),
        };
        let Some(row) = row else {
            return;
        };
        form.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        let pick = if extend { Pick::Range } else { Pick::Only };
        self.browse_pick(row, pick, cx);
    }

    pub(crate) fn browse_toggle(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Browse(form)) = &self.files.dialog {
            self.browse_pick(form.cursor, Pick::Toggle, cx);
        }
    }

    pub(crate) fn browse_select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Browse(form)) = &mut self.files.dialog {
            let tree = form.tree.clone();
            let usable = form.rows.iter().copied();
            form.selected = usable
                .filter(|&n| tree.nodes[n].problem.is_none())
                .collect();
            cx.notify();
        }
    }

    /// Enter：資料夾進去，檔案解選著的。
    pub(crate) fn browse_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Browse(form)) = &self.files.dialog else {
            return;
        };
        match form.rows.get(form.cursor) {
            Some(&node) if form.tree.nodes[node].folder => self.browse_enter(node, window, cx),
            _ => self.browse_extract(window, cx),
        }
    }

    /// 「解壓縮選取的項目」。
    pub fn browse_extract(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Browse(form)) = &self.files.dialog else {
            return;
        };
        if form.state != BrowseState::Ready || form.into.is_none() || form.selected.is_empty() {
            return;
        }
        let Some(Dialog::Browse(form)) = self.end_dialog(window, cx) else {
            return;
        };
        let Some(into) = form.into.clone() else {
            return;
        };
        if self.ready(cx).is_none() {
            return;
        }
        let mut extract = Extract::new(form.archive.clone(), into);
        extract.stamp = form.stamp;
        extract.mode = ExtractMode::Here;
        extract.entries = Some(form.chosen());
        extract.base = form.tree.nodes[form.folder].path.clone();
        extract.passwords = form.password.iter().cloned().collect();
        extract.encoding = form.used;
        extract.allow_large = form.allow_large;
        let op = self.new_op(form.pane, Request::Extract(extract));
        self.submit(op, window, cx);
    }

    // ---- ISO ----

    fn mount(&mut self, iso: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(discs) = self.discs.clone() else {
            return;
        };
        if self.closing_started() {
            return;
        }
        let reply = discs.mount(&iso);
        self.disc_pending += 1;
        let name = file_name(&iso);
        self.say(t!(app_archive::mounting(&name)), cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.recv().await;
            let _ = this.update_in(cx, |main, window, cx| {
                match result {
                    Ok(Ok(root)) => {
                        main.notice = None;
                        main.drives_changed(0, cx);
                        main.open_disc(root, window, cx);
                    }
                    Ok(Err(error)) => {
                        main.say(t!(app_archive::not_mounted(&name, &error_text(&error))), cx)
                    }
                    Err(_) => main.say(t!(app_archive::mount_no_answer), cx),
                }
                main.disc_pending -= 1;
                main.close_if_done(window, cx);
            });
        })
        .detach();
    }

    /// 在新分頁打開掛好的光碟。
    fn open_disc(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let location = Location::Folder(root);
        // 正在回答別的事：分頁開在後面，不搶焦點。
        if self.files.dialog.is_some() {
            return self.open_in_new_tab(location, cx);
        }
        self.want(&location);
        self.ws.open_tab(location, true);
        self.tabs_changed(window, cx);
    }

    /// 停在這個磁碟上的欄先離開、放掉監看。回傳原本的位置。
    pub(crate) fn leave_drive(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(u64, Location, u64)> {
        let panes: Vec<(u64, Location)> = self
            .ws
            .tabs()
            .iter()
            .flat_map(|t| &t.panes)
            .filter(|p| {
                path::folder(&p.location).is_some_and(|folder| fileops::is_under(folder, root))
            })
            .map(|p| (p.id, p.location.clone()))
            .collect();
        self.release(&[root.to_path_buf()], cx);
        self.tree.forget_drive(root);
        let left = panes
            .into_iter()
            .filter_map(|(id, location)| {
                self.move_pane(id, Location::ThisPc, cx);
                Some((id, location, self.ws.pane_by_id(id)?.navigation()))
            })
            .collect();
        self.reload_all(cx);
        self.location_moved(window, cx);
        left
    }

    /// 沒做成：把 `leave_drive` 移走的欄放回去；使用者自己又移動過的那一欄不動。
    pub(crate) fn return_panes(
        &mut self,
        left: Vec<(u64, Location, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (id, location, navigation) in left {
            let same = |pane: &fm_core::pane::Pane| pane.navigation() == navigation;
            if self.ws.pane_by_id(id).is_some_and(same) {
                self.move_pane(id, location, cx);
            }
        }
        self.location_moved(window, cx);
    }

    /// 分頁是程式搬走的：視窗標題與過濾框跟著換。
    fn location_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_filter_input(window, cx);
        self.update_title(window);
    }

    fn move_pane(&mut self, id: u64, to: Location, cx: &mut Context<Self>) {
        self.leave_search(id, cx);
        if let Some(pane) = self.ws.pane_by_id_mut(id) {
            pane.relocate(to);
        }
        if let Some(ui) = self.panes.get_mut(&id) {
            ui.scroll = UniformListScrollHandle::new();
            ui.probe = None;
        }
    }

    /// `ticket`：AI 要求的退出，結果要回給它。
    pub(crate) fn eject(
        &mut self,
        target: PathBuf,
        ticket: Option<AiTicket>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ticket.is_none() && !self.disc_place(&target) {
            return self.eject_drive(target, window, cx);
        }
        let Some(discs) = self.discs.clone() else {
            return;
        };
        if self.closing_started() {
            return;
        }
        let (asked, ask) = async_channel::bounded(1);
        // 引擎在自己的執行緒叫這個，畫面放掉之後回一聲。
        let release: Release = Box::new(move |root| {
            let (done, wait) = async_channel::bounded(1);
            let _ = asked.try_send((root.to_path_buf(), done));
            wait
        });
        let reply = match &ticket {
            Some(ticket) => {
                let job = ticket.0.clone();
                discs.eject_unless(&target, release, Box::new(move || job.cancelled()))
            }
            None => discs.eject(&target, release),
        };
        self.disc_pending += 1;
        self.say(t!(app_archive::ejecting), cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut left = Vec::new();
            let mut drive = None;
            // 引擎沒有要求離開就結束時，這裡會收到錯誤，直接等結果。
            if let Ok((root, done)) = ask.recv().await {
                if let Ok(moved) =
                    this.update_in(cx, |main, window, cx| main.leave_drive(&root, window, cx))
                {
                    left = moved;
                }
                drive = Some(root);
                let _ = done.try_send(());
            }
            let result = reply.recv().await;
            let _ = this.update_in(cx, |main, window, cx| {
                match result {
                    Ok(Ok(())) => {
                        main.ai_ejected(ticket, &target, drive.as_deref(), None);
                        main.drives_changed(0, cx);
                        let what = drive.unwrap_or(target);
                        let what = what.to_string_lossy();
                        main.say(t!(app_archive::ejected(what.trim_end_matches('\\'))), cx);
                    }
                    failure => {
                        let why = match failure {
                            Ok(Err(error)) => Some(error_text(&error)),
                            _ => None,
                        };
                        let told = why
                            .clone()
                            .unwrap_or_else(|| t!(app_archive::eject_no_answer).to_owned());
                        main.ai_ejected(ticket, &target, drive.as_deref(), Some(told));
                        // 沒退成：回到原本的地方。
                        main.return_panes(left, window, cx);
                        match why {
                            Some(why) => main.say(t!(app_archive::not_ejected(&why)), cx),
                            None => main.say(t!(app_archive::eject_no_answer), cx),
                        }
                    }
                }
                main.reload_all(cx);
                main.save_soon(cx);
                main.disc_pending -= 1;
                main.close_if_done(window, cx);
            });
        })
        .detach();
    }
}
