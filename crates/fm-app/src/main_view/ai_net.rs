//! AI 要求的遠端動作：看連線、新增連線、列出、下載、上傳、改名、刪除、搬移。
//!
//! 跟使用者的傳輸共用同一個引擎與事件，用 `id` 分開：AI 的工作不動使用者的分頁與選取，
//! 不跳同名與部分擋下的視窗，沒做的寫在結果裡。要密碼、確認主機時沿用同一個詢問視窗。
//! 本機路徑在管道伺服器那一側已經過白名單；這裡只在動手前核對沒有被換掉。
//!
//! 改名、刪除、搬移、覆蓋每一次都先跳確認視窗。「確定」只能從視窗按
//! （`Main::confirm_ai`），管道上沒有對應的要求。按下之後重新列一次、重新檢查，
//! 跟視窗上列的不一樣（或連線改指到別台）就不做。
//!
//! 給 AI 的文字由錯誤種類決定（`fm_core::net::ai_text`），不帶金鑰檔路徑與指紋；
//! 視窗上的訊息照舊完整。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fm_core::ai_job::{AiJob, AiTicket, JobProgress, JobStatus};
use fm_core::format::{size_text, visible};
use fm_core::net::{
    Answer as Reply, Clash, Command, Decision, Event, Facts, FailKind, Inside, ItemReport,
    ItemState, Login, MOVED_BUT, Protocol, Refused, RemoteEntry, RemoteKind, RemotePath,
    RemoteTarget, Site, UPLOADED_BUT, Work, WorkProgress, ai_text,
};
use fm_core::remote::{
    AiWork, Answer, FailedPath, NewSite, Refusal, RemoteItem, RemotePage, SiteAdded, SiteList,
    SiteRef, SiteView, Transferred,
};
use fm_core::site;
use gpui_kit::*;

use super::ai_jobs::{MOST, MOST_NOTES, MOVED, in_place};
use super::files::Dialog;
use super::net_work::describe;
use super::{Main, local_time_text};

/// 清單一頁最多幾項、路徑合計最多幾個字（跟看壓縮檔一樣）。
const PAGE_ITEMS: usize = 200;
const PAGE_CHARS: usize = 20_000;
/// 列清單超過這麼久才列在傳輸清單。
const SHOW_AFTER: Duration = Duration::from_secs(1);
const NO_SERVICE: &str = "這個版本沒有遠端連線。";
const CHANGED_AFTER: &str =
    "確認之後伺服器或電腦上的內容變了，沒有做任何事。請重新列出再要求一次。";
const SITE_CHANGED: &str = "連線設定變了，沒有做任何事。請重新要求一次。";
const STOPPED_BY_CHANGE: &str =
    "這條連線的設定改了，做到一半停下來。不確定做到哪裡，請重新列出再要求一次。";
const UNSURE: &str = "不確定做到哪裡，請重新列出。";

/// 沒有種類可以看的文字（注意事項、不確定的原因）。
fn plain(message: &str) -> String {
    ai_text(FailKind::Other, message)
}

/// 連線中斷給 AI 的說法：只看種類，引擎的原文只給視窗看。
fn lost_text(kind: FailKind) -> String {
    let why = match kind {
        FailKind::IdentityChanged
        | FailKind::Certificate
        | FailKind::KeyFile
        | FailKind::Encryption => ai_text(kind, ""),
        _ => "可以再試一次；還是不行請使用者在檔案總管查看原因。".to_owned(),
    };
    format!("連線中斷了。{why}")
}

/// 確認視窗上寫的是哪一台：類型、主機、埠、帳號。
#[derive(Clone, PartialEq)]
struct Destination(Protocol, String, u16, String);

impl Destination {
    fn of(site: &Site) -> Self {
        Self(
            site.protocol,
            site.host.clone(),
            site.port,
            site.user.clone(),
        )
    }

    fn shown(&self) -> String {
        let Self(protocol, host, port, user) = self;
        let protocol = match protocol {
            Protocol::Auto => "自動",
            Protocol::Sftp => "SFTP",
            Protocol::FtpsExplicit => "FTPS",
            Protocol::FtpsImplicit => "FTPS（隱含式）",
            Protocol::Ftp => "FTP，沒有加密",
        };
        // IPv6 位址自己就有冒號。
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.clone()
        };
        format!("{protocol}　{user}@{host}:{port}")
    }
}

/// 一件交給引擎的 AI 工作。
pub struct AiTransfer {
    pub ticket: AiTicket,
    pub site: String,
    /// 目前交給引擎的那一件。
    id: u64,
    /// 傳輸清單上的字（不含「AI 要求」）。
    pub title: String,
    pub progress: WorkProgress,
    since: Instant,
    /// 已經叫引擎停了，在等它回報。
    cancelling: bool,
    /// 結果，一路累積。
    out: Transferred,
    step: Step,
    /// AI 原本要求的；確認之後照它重新列、重新查。
    want: AiWork,
    approval: Approval,
    /// 這一步是照哪一個限定資料夾排的（清單交出去之前比對）。
    limit: String,
}

/// 確認視窗上列的依據：按下確定之後要一模一樣才動手。
#[derive(Clone, PartialEq)]
pub struct Seen {
    work: Work,
    clashes: Vec<Clash>,
    refused: Vec<Refused>,
    warnings: Vec<String>,
    inside: Vec<Inside>,
    to: Destination,
}

enum Approval {
    NotNeeded,
    /// 查完要問使用者。
    Needed,
    /// 視窗開著（或在排隊）。
    Waiting(Box<Seen>),
    /// 使用者按了確定。
    Given(Box<Seen>),
}

/// 列完上一層之後要做什麼。
enum Then {
    Download(PathBuf),
    Rename(String),
    Delete,
    Move(RemotePath),
}

enum Step {
    /// 連線有限定資料夾時，動手前先確認路上的每一層都是真的資料夾，不是指到外面的捷徑。
    Guard {
        /// 由淺到深；第一個是正在查的（列它的上一層）。
        need: VecDeque<RemotePath>,
        entries: Vec<RemoteEntry>,
        then: Box<Step>,
    },
    List {
        folder: Option<RemotePath>,
        offset: u64,
        entries: Vec<RemoteEntry>,
    },
    /// 先列出上一層：引擎要知道每一項現在是檔案還是資料夾。
    Find {
        then: Then,
        paths: Vec<RemotePath>,
        /// 還要列的上一層；第一個是正在列的。
        parents: VecDeque<RemotePath>,
        entries: Vec<RemoteEntry>,
        items: Vec<RemoteTarget>,
    },
    Check(Work),
    /// 等使用者按確認視窗；引擎這時沒有事。
    Confirm,
    Run(Work),
}

/// 引擎檢查的結果：可做幾項、同名、不能做、注意事項、資料夾裡有什麼。
type Checked = (usize, Vec<Clash>, Vec<Refused>, Vec<String>, Vec<Inside>);

/// 確認視窗要寫的。
pub struct AiConfirm {
    /// `AiJob::id`。
    pub job: u64,
    pub title: String,
    pub button: &'static str,
    /// 哪一台、完整路徑、會蓋掉什麼。
    pub lines: Vec<String>,
    pub warnings: Vec<String>,
}

impl AiTransfer {
    pub fn running(&self) -> bool {
        matches!(self.step, Step::Run(_))
    }

    pub fn uploading(&self) -> bool {
        matches!(self.step, Step::Run(Work::Upload { .. }))
    }

    /// 交給引擎在做的那一件。
    pub(super) fn running_work(&self) -> Option<&Work> {
        match &self.step {
            Step::Run(work) => Some(work),
            _ => None,
        }
    }

    /// 要讀寫的本機位置（含還在列、在查、等確認的）在不在 `inside` 裡。
    pub(super) fn uses_local(&self, inside: impl Fn(&PathBuf) -> bool) -> bool {
        match &self.want {
            AiWork::RemoteUpload { sources, .. } => sources.iter().any(inside),
            AiWork::RemoteDownload { into, .. } => inside(into),
            _ => false,
        }
    }

    fn confirming(&self) -> bool {
        matches!(self.step, Step::Confirm)
    }

    /// 傳輸清單上要不要有這一列。
    pub fn shown(&self) -> bool {
        !matches!(self.want, AiWork::RemoteList { .. })
            || self.since.elapsed() >= SHOW_AFTER
            || self.ticket.status() == JobStatus::WaitingUser
    }

    /// 改動伺服器上原有東西的動詞；列出、下載、不覆蓋的上傳沒有。
    fn verb(&self) -> Option<&'static str> {
        match &self.want {
            AiWork::RemoteRename { .. } => Some("改名"),
            AiWork::RemoteDelete { .. } => Some("刪除"),
            AiWork::RemoteMove { .. } => Some("搬移"),
            AiWork::RemoteUpload { replace: true, .. } => Some("覆蓋"),
            _ => None,
        }
    }
}

fn failure(message: impl Into<String>) -> Answer {
    Answer::error(Refusal::Failed, message)
}

fn bad(message: impl Into<String>) -> Answer {
    Answer::error(Refusal::BadRequest, message)
}

fn failed_path(path: impl Into<String>, reason: impl Into<String>) -> FailedPath {
    FailedPath {
        path: path.into(),
        reason: reason.into(),
    }
}

fn finish(job: &AiTransfer, cancelled: bool) {
    let mut out = job.out.clone();
    for failed in &mut out.failed {
        failed.reason = plain(&failed.reason);
    }
    out.notes = out.notes.iter().map(|note| plain(note)).collect();
    out.complete = !cancelled && out.failed.is_empty() && out.skipped.is_empty();
    out.outputs_total = out.outputs.len() as u64;
    out.skipped_total = out.skipped.len() as u64;
    out.failed_total = out.failed.len() as u64;
    out.outputs.truncate(MOST);
    out.skipped.truncate(MOST);
    out.failed.truncate(MOST);
    out.notes.truncate(MOST_NOTES);
    let answer = match job.want {
        AiWork::RemoteRename { .. } | AiWork::RemoteDelete { .. } | AiWork::RemoteMove { .. } => {
            Answer::Changed(out)
        }
        _ => Answer::Transferred(out),
    };
    if cancelled {
        job.ticket.finish_cancelled(Some(answer));
    } else {
        job.ticket.finish(answer);
    }
}

/// 要求取代、卻只能略過的原因，寫在 `notes`（同一句只寫一次）。
fn note_why(out: &mut Transferred, clash: &Clash, moving: bool) {
    let Some(why) = &clash.cannot_replace else {
        return;
    };
    // 只有資料夾撞資料夾才有「改傳裡面的項目」這條路。
    let why = if clash.existing.folder && clash.incoming.folder {
        let verb = if moving { "搬到" } else { "上傳到" };
        format!("已經有同名資料夾，不能取代；可以改成把裡面的項目{verb}那個資料夾")
    } else {
        why.clone()
    };
    if !out.notes.contains(&why) {
        out.notes.push(why);
    }
}

/// 父資料夾和裡面的項目一起要刪：裡面的跟著父資料夾就好，不重複列、不重複數。
fn without_nested(items: Vec<RemoteTarget>, notes: &mut Vec<String>) -> Vec<RemoteTarget> {
    let folders: Vec<RemotePath> = items
        .iter()
        .filter(|i| i.kind == RemoteKind::Folder)
        .map(|i| i.path.clone())
        .collect();
    let mut kept: Vec<RemoteTarget> = Vec::new();
    for item in items {
        if let Some(parent) = folders
            .iter()
            .find(|f| **f != item.path && item.path.is_under(f))
        {
            notes.push(format!(
                "「{}」在要刪的資料夾「{parent}」裡，跟著那個資料夾一起處理。",
                item.path
            ));
        } else if !kept.iter().any(|k| k.path == item.path) {
            kept.push(item);
        }
    }
    kept
}

/// 資料夾在前面，照名稱排；讀不出名稱的不列。
fn page(site: SiteRef, folder: String, mut entries: Vec<RemoteEntry>, offset: u64) -> RemotePage {
    let all = entries.len();
    entries.retain(|e| e.path.is_some());
    let unreadable = all - entries.len();
    entries.sort_by_cached_key(|e| (e.kind != RemoteKind::Folder, site::sort_key(&e.name)));
    let total = entries.len() as u64;
    let mut chars = 0;
    let mut shown: Vec<RemoteItem> = Vec::new();
    for entry in entries.into_iter().skip(offset as usize).take(PAGE_ITEMS) {
        let Some(path) = entry.path else {
            continue;
        };
        chars += path.as_str().chars().count();
        if chars > PAGE_CHARS && !shown.is_empty() {
            break;
        }
        shown.push(RemoteItem {
            path: path.to_string(),
            kind: entry.kind,
            size: entry.size.filter(|_| entry.kind == RemoteKind::File),
            modified: entry.modified,
        });
    }
    let end = offset + shown.len() as u64;
    RemotePage {
        site,
        folder,
        entries: shown,
        total,
        offset,
        next_offset: (end < total).then_some(end),
        note: (unreadable > 0).then(|| format!("有 {unreadable} 個名稱讀不出來的項目沒有列出。")),
    }
}

/// 傳輸清單上的字與第一步。
fn first_step(want: &AiWork, name: &str) -> Option<(String, Step)> {
    let many = |paths: &[RemotePath]| match paths {
        [one] => format!("「{}」", one.name().unwrap_or("/")),
        _ => format!(" {} 個項目", paths.len()),
    };
    let find = |then: Then, paths: &[RemotePath]| {
        let mut parents = VecDeque::new();
        for parent in paths.iter().filter_map(RemotePath::parent) {
            if !parents.contains(&parent) {
                parents.push_back(parent);
            }
        }
        Step::Find {
            then,
            paths: paths.to_vec(),
            parents,
            entries: Vec::new(),
            items: Vec::new(),
        }
    };
    Some(match want {
        AiWork::RemoteList { folder, offset, .. } => (
            format!("列出「{name}」的資料夾"),
            Step::List {
                folder: folder.clone(),
                offset: *offset,
                entries: Vec::new(),
            },
        ),
        AiWork::RemoteDownload { paths, into, .. } => (
            format!("下載{}到 {}", many(paths), into.to_string_lossy()),
            find(Then::Download(into.clone()), paths),
        ),
        AiWork::RemoteUpload { sources, into, .. } => {
            let work = Work::Upload {
                items: sources.clone(),
                into: into.clone(),
            };
            (describe(&work), Step::Check(work))
        }
        AiWork::RemoteRename { path, name, .. } => (
            format!("把「{}」改名為「{name}」", path.name().unwrap_or("/")),
            find(Then::Rename(name.clone()), std::slice::from_ref(path)),
        ),
        AiWork::RemoteDelete { paths, .. } => {
            (format!("刪除{}", many(paths)), find(Then::Delete, paths))
        }
        AiWork::RemoteMove { paths, into, .. } => (
            format!("搬移{}到 {into}", many(paths)),
            find(Then::Move(into.clone()), paths),
        ),
        _ => return None,
    })
}

/// 對一個遠端位置做什麼。
#[derive(Clone, Copy, PartialEq)]
enum Touch {
    /// 走進這個資料夾（列出、上傳到、搬到）。
    Enter,
    /// 讀這一項。
    Read,
    /// 改名、刪除、搬走這一項：限定的資料夾本身不行。
    Change,
}

/// 這件工作碰到的遠端位置。
fn touched(want: &AiWork) -> Vec<(&RemotePath, Touch)> {
    fn each(paths: &[RemotePath], how: Touch) -> impl Iterator<Item = (&RemotePath, Touch)> {
        paths.iter().map(move |p| (p, how))
    }
    match want {
        AiWork::RemoteList { folder, .. } => folder.iter().map(|f| (f, Touch::Enter)).collect(),
        AiWork::RemoteDownload { paths, .. } => each(paths, Touch::Read).collect(),
        AiWork::RemoteUpload { into, .. } => vec![(into, Touch::Enter)],
        AiWork::RemoteRename { path, .. } => vec![(path, Touch::Change)],
        AiWork::RemoteDelete { paths, .. } => each(paths, Touch::Change).collect(),
        AiWork::RemoteMove { paths, into, .. } => each(paths, Touch::Change)
            .chain([(into, Touch::Enter)])
            .collect(),
        _ => Vec::new(),
    }
}

fn tool_of(want: &AiWork) -> &'static str {
    match want {
        AiWork::RemoteList { .. } => "remote_list",
        AiWork::RemoteDownload { .. } => "remote_download",
        AiWork::RemoteUpload { .. } => "remote_upload",
        AiWork::RemoteRename { .. } => "remote_rename",
        AiWork::RemoteDelete { .. } => "remote_delete",
        AiWork::RemoteMove { .. } => "remote_move",
        _ => "",
    }
}

fn site_closed(site: &Site) -> String {
    format!(
        "使用者沒有開放「{}」這個連線給 AI，沒有做任何事。要用的話請使用者在側欄這個連線的編輯視窗打開「AI 可以用」；不要重試。",
        site.name
    )
}

/// 這個連線現在不准做這件事的話，回要告訴 AI 的話。
fn site_refusal(site: &Site, want: &AiWork) -> Option<String> {
    if !site.ai.allowed {
        return Some(site_closed(site));
    }
    let Ok(root) = site.ai.folder() else {
        return Some(format!(
            "「{}」這個連線的「AI 只能用這個資料夾底下」寫的不是遠端路徑，沒有做任何事。請使用者到這個連線的編輯視窗改好；不要重試。",
            site.name
        ));
    };
    let outside = touched(want).into_iter().find(|(path, how)| {
        !site.ai.covers(path) || (*how == Touch::Change && root.as_ref() == Some(*path))
    });
    outside.map(|(path, _)| {
        format!(
            "「{path}」不在 AI 可以用的範圍：這個連線只開放「{}」底下。沒有做任何事；要改請使用者到這個連線的編輯視窗，不要重試。",
            site.ai.root.trim()
        )
    })
}

/// 限定資料夾以下、動手時會走過的每一層（由淺到深）。
fn walked(site: &Site, want: &AiWork) -> VecDeque<RemotePath> {
    let mut need = Vec::new();
    let Ok(Some(root)) = site.ai.folder() else {
        return need.into();
    };
    for (path, how) in touched(want) {
        let mut at = match how {
            Touch::Enter => Some(path.clone()),
            Touch::Read | Touch::Change => path.parent(),
        };
        while let Some(folder) = at.filter(|f| *f != root && f.is_under(&root)) {
            at = folder.parent();
            if !need.contains(&folder) {
                need.push(folder);
            }
        }
    }
    need.sort_by_key(|f| f.as_str().len());
    need.into()
}

/// [`first_step`]，前面加上需要的檢查。
fn guarded_step(want: &AiWork, site: &Site) -> Option<(String, Step)> {
    let (title, step) = first_step(want, &site.name)?;
    let need = walked(site, want);
    let step = if need.is_empty() {
        step
    } else {
        Step::Guard {
            need,
            entries: Vec::new(),
            then: Box::new(step),
        }
    };
    Some((title, step))
}

fn facts(facts: &Facts) -> String {
    let size = match (facts.folder, facts.size) {
        (true, _) => "資料夾".to_owned(),
        (false, Some(size)) => size_text(size),
        (false, None) => "大小不明".to_owned(),
    };
    match facts.modified {
        Some(at) => format!("{size}　{}", local_time_text(site::time(at))),
        None => size,
    }
}

/// 這一項因為同名而不會做。
fn skipping(clashes: &[Clash], source: &str, replace: bool) -> bool {
    clashes
        .iter()
        .any(|c| c.incoming.path == source && (!replace || c.cannot_replace.is_some()))
}

/// 這個上傳來源併進同名資料夾之後，裡面每個檔案都撞到不能取代的：沒有東西可傳。
fn merged_with_nothing_new(clashes: &[Clash], inside: &[Inside], source: &str) -> bool {
    let Some(found) = inside.iter().find(|i| i.path == source) else {
        return false;
    };
    let stuck = clashes
        .iter()
        .filter(|c| {
            !c.incoming.folder
                && c.cannot_replace.is_some()
                && c.incoming.path != source
                && Path::new(&c.incoming.path).starts_with(source)
        })
        .count() as u64;
    found.files > 0 && stuck == found.files
}

/// 確認視窗的內容。`direct`：這台伺服器不能改名，取代是直接蓋掉原檔。
fn confirm_card(job: u64, site: &Site, seen: &Seen, replace: bool) -> AiConfirm {
    let mut lines = vec![format!("連線：{}（{}）", site.name, seen.to.shown())];
    let refused = |path: &str| seen.refused.iter().any(|r| r.path == path);
    let mut warnings = seen.warnings.clone();
    let (title, button) = match &seen.work {
        Work::Rename { item, name } => {
            lines.push(format!("原本：{}", item.path));
            if let Some(to) = item.path.parent().and_then(|p| p.join(name)) {
                lines.push(format!("改成：{to}"));
            }
            ("AI 要求改名".to_owned(), "改名")
        }
        Work::Delete { items } => {
            let going: Vec<&RemoteTarget> =
                items.iter().filter(|i| !refused(i.path.as_str())).collect();
            for item in &going {
                let what = match item.kind {
                    RemoteKind::Folder => {
                        match seen.inside.iter().find(|i| i.path == item.path.as_str()) {
                            Some(i) => format!(
                                "（資料夾，裡面有 {} 個檔案、{} 個資料夾，一起刪）",
                                i.files, i.folders
                            ),
                            None => "（資料夾，裡面的東西一起刪）".to_owned(),
                        }
                    }
                    RemoteKind::Link => "（捷徑，只刪捷徑本身）".to_owned(),
                    _ => String::new(),
                };
                lines.push(format!("{}{what}", item.path));
            }
            warnings.push("伺服器上沒有資源回收筒，刪掉救不回來。".into());
            (
                format!("AI 要求永久刪除 {} 個項目", going.len()),
                "永久刪除",
            )
        }
        Work::Move { items, into } => {
            let mut going = 0;
            for item in items.iter().filter(|i| !refused(i.path.as_str())) {
                let skip = skipping(&seen.clashes, item.path.as_str(), replace);
                let note = if skip {
                    "（目的地已經有同名的，略過）"
                } else {
                    going += 1;
                    ""
                };
                lines.push(format!("從：{}{note}", item.path));
            }
            lines.push(format!("搬到：{into}"));
            (format!("AI 要求搬移 {going} 個項目"), "搬移")
        }
        Work::Upload { items, into } => {
            for item in items {
                lines.push(format!("上傳：{}", item.to_string_lossy()));
            }
            lines.push(format!("到：{into}"));
            if site.direct {
                lines.push("上傳方式：直接用正式名稱上傳".into());
            }
            if seen.clashes.is_empty() {
                lines.push("遠端沒有同名的項目，不會蓋掉任何東西。".into());
            }
            ("AI 要求上傳並覆蓋".to_owned(), "覆蓋")
        }
        _ => ("AI 要求".to_owned(), "確定"),
    };
    if replace {
        let mut overwrites = false;
        for clash in &seen.clashes {
            match &clash.cannot_replace {
                None => {
                    overwrites = true;
                    lines.push(format!("會蓋掉：{}", clash.existing.path));
                    lines.push(format!("　現在的：{}", facts(&clash.existing)));
                    lines.push(format!("　換成的：{}", facts(&clash.incoming)));
                }
                Some(why) => lines.push(format!("略過：{}（{why}）", clash.existing.path)),
            }
        }
        if overwrites {
            warnings.push("蓋掉的檔案不能復原。".into());
            if site.direct && !warnings.iter().any(|w| w.contains("直接蓋掉")) {
                warnings.push(
                    "這台伺服器不能改名，取代時會直接蓋掉原檔，中途斷線原檔就不完整。".into(),
                );
            }
        }
    }
    for item in &seen.refused {
        lines.push(format!("不能做：{}（{}）", item.path, item.message));
    }
    AiConfirm {
        job,
        title,
        button,
        lines: lines.iter().map(|l| visible(l)).collect(),
        warnings: warnings.iter().map(|w| visible(w)).collect(),
    }
}

impl Main {
    fn ai_view(&self, found: &Site) -> SiteView {
        SiteView {
            id: found.id.clone(),
            name: found.name.clone(),
            protocol: found.protocol,
            host: found.host.clone(),
            port: found.port,
            user: found.user.clone(),
            login: match found.login {
                Login::Password => "password",
                Login::Key(_) => "key",
                Login::Agent => "agent",
            }
            .to_owned(),
            start: found.start.clone(),
            connected: self.net.live.contains(&found.id) || self.net.ai_live.contains(&found.id),
        }
    }

    pub(crate) fn ai_sites(&mut self, cx: &mut Context<Self>) -> Answer {
        if !self.can_connect() {
            return failure(NO_SERVICE);
        }
        self.reload_sites(cx);
        let closed = self.settings.sites.iter().filter(|s| !s.ai.allowed);
        let closed = closed.count();
        Answer::Sites(SiteList {
            sites: self
                .settings
                .sites
                .iter()
                .filter(|s| s.ai.allowed)
                .map(|s| self.ai_view(s))
                .collect(),
            note: (closed > 0).then(|| {
                format!("另有 {closed} 個連線使用者沒有開放給 AI（在連線的編輯視窗設定）。")
            }),
        })
    }

    /// 檢查規則跟表單用同一份；主機、埠、帳號、類型都一樣的不重複加。
    pub(crate) fn ai_add_site(&mut self, new: NewSite, cx: &mut Context<Self>) -> Answer {
        if !self.can_connect() {
            return failure(NO_SERVICE);
        }
        let login = match (&new.key, new.agent) {
            (Some(_), true) => return bad("key 與 agent 只能擇一。"),
            (Some(_), false) => Login::Key(PathBuf::new()),
            (None, true) => Login::Agent,
            (None, false) => Login::Password,
        };
        if login != Login::Password && !matches!(new.protocol, Protocol::Auto | Protocol::Sftp) {
            return bad("FTP 與 FTPS 只能用密碼登入，不能給 key 或 agent。");
        }
        let mut base = super::net_forms::blank();
        (base.protocol, base.login) = (new.protocol, login);
        // 沒加密的 FTP 要使用者自己同意；這裡先讓其他欄位照常檢查。
        base.plain_accepted = true;
        let port = match new.port {
            Some(port) => port.to_string(),
            None if new.protocol == Protocol::Auto => String::new(),
            None => new.protocol.default_port().to_string(),
        };
        let draft = site::Draft {
            name: new.name,
            host: new.host,
            port,
            user: new.user,
            key: new.key.unwrap_or_default(),
            start: new.start.unwrap_or_default(),
        };
        let mut found = match site::validate(&base, &draft) {
            Ok(found) => found,
            Err(why) => return bad(why),
        };
        found.plain_accepted = false;
        found.direct = new.direct;
        let same = {
            let found = found.clone();
            move |old: &Site| {
                let kind = if found.protocol == Protocol::Auto {
                    // 只跟「自動」或自動認出來的比；認出來之後類型與埠會改掉。
                    let automatic = old.protocol == Protocol::Auto || old.detected;
                    automatic
                        && if found.port == 0 {
                            old.port == 0 || old.port == old.protocol.default_port()
                        } else {
                            old.port == found.port
                        }
                } else {
                    old.protocol == found.protocol && old.port == found.port
                };
                kind && old.host.eq_ignore_ascii_case(&found.host) && old.user == found.user
            }
        };
        // 排隊的時候使用者可能把開關關掉了：存之前重讀再看一次。
        self.reload_ai(cx);
        if !self.settings.remote.enabled {
            return Answer::error(Refusal::AiOff, "「AI 連線」已經關掉，沒有做任何事。");
        }
        if let Some(why) = self.settings.remote.allow.refusal("remote_add") {
            return Answer::error(Refusal::NotAllowed, why);
        }
        if let Some(old) = self.settings.sites.iter().find(|s| same(s)) {
            if !old.ai.allowed {
                return Answer::error(Refusal::NotAllowed, site_closed(old));
            }
            return Answer::Added(SiteAdded {
                site: self.ai_view(old),
                existed: true,
            });
        }
        // 同一台、同一個帳號已經有限制的：新的一筆照樣限制，換個類型或埠再加一次不能繞過。
        let same_account = self
            .settings
            .sites
            .iter()
            .filter(|s| s.host.eq_ignore_ascii_case(&found.host) && s.user == found.user);
        let mut limit = None;
        for old in same_account.filter(|s| !s.ai.is_default()) {
            if limit.is_none() || !old.ai.allowed {
                limit = Some(old.ai.clone());
            }
        }
        found.ai = limit.unwrap_or_default();
        found.id = self.new_site_id();
        // 新的一筆名下沒有存任何密碼。
        found.remember = false;
        self.change_sites(
            |sites| {
                if !sites.iter().any(&same) {
                    sites.push(found.clone());
                }
            },
            cx,
        );
        let Some(now) = self.settings.sites.iter().find(|s| same(s)) else {
            return failure("連線沒有加上。");
        };
        Answer::Added(SiteAdded {
            existed: now.id != found.id,
            site: self.ai_view(now),
        })
    }

    /// 名稱或 `id` → 連線。
    #[allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則
    fn ai_find_site(
        &mut self,
        connection: &str,
        cx: &mut Context<Self>,
    ) -> Result<SiteRef, Answer> {
        if !self.can_connect() {
            return Err(failure(NO_SERVICE));
        }
        self.reload_sites(cx);
        let sites = &self.settings.sites;
        let found = match sites.iter().find(|s| s.id == connection) {
            Some(found) => found,
            None => {
                let named: Vec<&Site> = sites.iter().filter(|s| s.name == connection).collect();
                match named[..] {
                    [one] => one,
                    [] => {
                        return Err(bad(format!(
                            "找不到連線「{connection}」。先用 remote_sites 查有哪些連線。"
                        )));
                    }
                    _ => {
                        return Err(bad(format!(
                            "有兩個以上叫「{connection}」的連線，請改用 id（用 remote_sites 查）。"
                        )));
                    }
                }
            }
        };
        if !found.ai.allowed {
            return Err(Answer::error(Refusal::NotAllowed, site_closed(found)));
        }
        Ok(SiteRef {
            id: found.id.clone(),
            name: found.name.clone(),
        })
    }

    /// 列出、下載、上傳、改名、刪除、搬移。
    pub(crate) fn ai_remote(&mut self, ticket: AiTicket, mut want: AiWork, cx: &mut Context<Self>) {
        let connection = match &want {
            AiWork::RemoteList { connection, .. }
            | AiWork::RemoteDownload { connection, .. }
            | AiWork::RemoteUpload { connection, .. }
            | AiWork::RemoteRename { connection, .. }
            | AiWork::RemoteDelete { connection, .. }
            | AiWork::RemoteMove { connection, .. } => connection.clone(),
            _ => return,
        };
        let found = match self.ai_find_site(&connection, cx) {
            Ok(found) => found,
            Err(refused) => return ticket.finish(refused),
        };
        if !self.define(&found.id) {
            return ticket.fail("這筆連線已經不在了。");
        }
        let Some(site) = self.site(&found.id).cloned() else {
            return ticket.fail("這筆連線已經不在了。");
        };
        // 有限定資料夾、又沒指定要看哪裡：看限定的那一個。
        if let AiWork::RemoteList { folder, .. } = &mut want
            && folder.is_none()
            && let Ok(Some(root)) = site.ai.folder()
        {
            *folder = Some(root);
        }
        if let Some(why) = self.ai_refusal(&site, &want) {
            return ticket.finish(Answer::error(Refusal::NotAllowed, why));
        }
        let Some((title, step)) = guarded_step(&want, &site) else {
            return;
        };
        let approval = match &want {
            AiWork::RemoteRename { .. }
            | AiWork::RemoteDelete { .. }
            | AiWork::RemoteMove { .. }
            | AiWork::RemoteUpload { replace: true, .. } => Approval::Needed,
            _ => Approval::NotNeeded,
        };
        let id = self.net.next_id();
        self.net.ai.push(AiTransfer {
            ticket,
            site: found.id.clone(),
            id,
            title,
            progress: WorkProgress::default(),
            since: Instant::now(),
            cancelling: false,
            out: Transferred {
                site: found,
                ..Default::default()
            },
            step,
            want,
            approval,
            limit: site.ai.root.clone(),
        });
        self.ai_send(self.net.ai.len() - 1);
        cx.notify();
    }

    /// 動手或交出結果前重讀別的視窗改過的開關與連線；讀不到就用手上的。
    pub(super) fn reload_ai(&mut self, cx: &mut Context<Self>) {
        self.reload_remote_settings(cx);
        self.reload_sites(cx);
    }

    /// 開關或連線的限制現在不准這件事的話，回原因。
    fn ai_refusal(&self, site: &Site, want: &AiWork) -> Option<String> {
        if !self.settings.remote.enabled {
            return Some("「AI 連線」已經關掉，沒有做任何事。".to_owned());
        }
        let switched_off = self.settings.remote.allow.refusal(tool_of(want));
        switched_off.or_else(|| site_refusal(site, want))
    }

    /// 這個連線的 AI 限制改了：現在不准的，還沒動手的不做，做到一半的停下來。
    pub(crate) fn ai_permission_changed(&mut self, id: &str) {
        let Some(site) = self.site(id).cloned() else {
            return;
        };
        let mut at = 0;
        while at < self.net.ai.len() {
            let job = &self.net.ai[at];
            let why = (job.site == id)
                .then(|| self.ai_refusal(&site, &job.want))
                .flatten();
            match why {
                Some(_) if job.running() => {
                    job.ticket.cancel();
                    at += 1;
                }
                Some(why) => self.ai_drop(at, Some(why)),
                None => at += 1,
            }
        }
    }

    /// 列出途中限定的資料夾改了：照現在的限定重查一次。
    fn ai_relimit(&mut self, at: usize, site: &Site) {
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        job.limit = site.ai.root.clone();
        if let AiWork::RemoteList { folder, .. } = &mut job.want
            && folder.is_none()
            && let Ok(Some(root)) = site.ai.folder()
        {
            *folder = Some(root);
        }
        if let Some(why) = self.ai_refusal(site, &self.net.ai[at].want) {
            return self.ai_drop(at, Some(why));
        }
        let job = &mut self.net.ai[at];
        let Some((_, step)) = guarded_step(&job.want, site) else {
            return;
        };
        job.step = step;
        job.id = next;
        self.ai_send(at);
    }

    /// 走過的一層查完了：是真的資料夾才往下。
    fn ai_guarded(&mut self, at: usize) {
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        let Step::Guard {
            need,
            entries,
            then,
        } = &mut job.step
        else {
            return;
        };
        let Some(folder) = need.pop_front() else {
            return;
        };
        let kind = entries
            .iter()
            .find(|e| e.path.as_ref() == Some(&folder))
            .map(|e| e.kind);
        entries.clear();
        let why = match kind {
            Some(RemoteKind::Folder) => None,
            Some(RemoteKind::Link) => Some(format!(
                "「{folder}」是捷徑連結，可能指到開放範圍以外；這個連線限定了資料夾，沒有做任何事。"
            )),
            _ => Some(format!(
                "伺服器的清單裡沒有「{folder}」這個資料夾（不存在，或清單不列它），沒有做任何事。"
            )),
        };
        if let Some(why) = why {
            return self.ai_drop(at, Some(why));
        }
        job.id = next;
        if need.is_empty() {
            let then = std::mem::replace(then.as_mut(), Step::Confirm);
            job.step = then;
        }
        self.ai_send(at);
    }

    /// 把目前這一步交給引擎。
    fn ai_send(&mut self, at: usize) {
        let job = &self.net.ai[at];
        let (id, site) = (job.id, job.site.clone());
        let command = match &job.step {
            Step::Guard { need, .. } => Command::List {
                id,
                site,
                path: need.front().and_then(RemotePath::parent),
            },
            Step::List { folder, .. } => Command::List {
                id,
                site,
                path: folder.clone(),
            },
            Step::Find { parents, .. } => Command::List {
                id,
                site,
                path: parents.front().cloned(),
            },
            Step::Check(work) => {
                // 開始傳之前再核對一次位置沒有被換成連結。
                if !local_in_place(work) {
                    return self.ai_drop(at, Some(MOVED.to_owned()));
                }
                Command::Prepare {
                    id,
                    site,
                    work: work.clone(),
                }
            }
            Step::Confirm | Step::Run(_) => return,
        };
        self.net.send(command);
    }

    /// 還沒動手就結束：`why` 是沒做成的原因，`None` 是取消。
    fn ai_drop(&mut self, at: usize, why: Option<String>) {
        let job = self.net.ai.remove(at);
        self.net.send(Command::Cancel { id: job.id });
        match why {
            Some(why) => job.ticket.fail(why),
            None => job.ticket.finish_cancelled(None),
        }
    }

    /// 不用動手就有結果了（例如全部都不能做）。
    fn ai_end_idle(&mut self, at: usize) {
        let job = self.net.ai.remove(at);
        self.net.send(Command::Cancel { id: job.id });
        finish(&job, false);
    }

    /// 引擎回給 AI 工作的事件在這裡處理掉；其他的原樣交回去。
    pub(crate) fn ai_server_event(
        &mut self,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Event> {
        let id = match &event {
            Event::Entries { id, .. }
            | Event::Listed { id, .. }
            | Event::Failed { id, .. }
            | Event::Prepared { id, .. }
            | Event::Progress { id, .. }
            | Event::Finished { id, .. } => *id,
            _ => return Some(event),
        };
        let Some(at) = self.net.ai.iter().position(|j| j.id == id) else {
            return Some(event);
        };
        match event {
            Event::Entries { entries, .. } => {
                if let Step::Guard { entries: all, .. }
                | Step::List { entries: all, .. }
                | Step::Find { entries: all, .. } = &mut self.net.ai[at].step
                {
                    all.extend(entries);
                }
            }
            Event::Listed { path, .. } => self.ai_listed(at, path, cx),
            Event::Failed { kind, message, .. } => {
                self.ai_failed(at, kind, message, window, cx);
            }
            Event::Prepared {
                ready,
                clashes,
                refused,
                warnings,
                inside,
                ..
            } => self.ai_prepared(at, (ready, clashes, refused, warnings, inside), window, cx),
            Event::Progress { progress, .. } => {
                let job = &mut self.net.ai[at];
                job.ticket.progress(JobProgress {
                    items_done: progress.items_done as u64,
                    items_total: progress.items_total as u64,
                    bytes_done: progress.bytes_done,
                    bytes_total: progress.bytes_total,
                });
                job.progress = progress;
            }
            Event::Finished {
                items,
                cancelled,
                resumable,
                left,
                from_start,
                ..
            } => self.ai_transferred(at, (items, left), cancelled, (resumable, from_start), cx),
            _ => {}
        }
        cx.notify();
        None
    }

    /// 檢查完了：直接做、先問使用者，或確認過的跟現在不一樣就不做。
    fn ai_prepared(
        &mut self,
        at: usize,
        (ready, clashes, refused, warnings, inside): Checked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 重新核對的時候被取消（或「AI 連線」關掉）：不往下做。
        if self.net.ai[at].ticket.cancelled() {
            return self.ai_drop(at, None);
        }
        // 別的視窗改了連線或開關的話，這件工作在重讀時就結束了。
        let id = self.net.ai[at].id;
        self.reload_ai(cx);
        let Some(at) = self.net.ai.iter().position(|j| j.id == id) else {
            return;
        };
        let found = self
            .settings
            .sites
            .iter()
            .find(|s| s.id == self.net.ai[at].site);
        let Some(site) = found.cloned() else {
            return self.ai_drop(at, Some("這筆連線已經不在了。".to_owned()));
        };
        if let Some(why) = self.ai_refusal(&site, &self.net.ai[at].want) {
            return self.ai_drop(at, Some(why));
        }
        let job = &mut self.net.ai[at];
        let Step::Check(work) = &job.step else {
            return;
        };
        let work = work.clone();
        job.out.notes.extend(warnings.clone());
        job.out.failed.extend(
            refused
                .iter()
                .map(|r| failed_path(r.path.clone(), ai_text(r.kind, &r.message))),
        );
        self.net.ai_live.insert(job.site.clone());
        let replace = matches!(
            job.want,
            AiWork::RemoteUpload { replace: true, .. } | AiWork::RemoteMove { replace: true, .. }
        );
        let seen = Seen {
            work: work.clone(),
            clashes,
            refused,
            warnings,
            inside,
            to: Destination::of(&site),
        };
        if let Approval::Given(before) = &job.approval {
            if before.to != seen.to {
                return self.ai_drop(at, Some(SITE_CHANGED.to_owned()));
            }
            if **before != seen {
                return self.ai_drop(at, Some(CHANGED_AFTER.to_owned()));
            }
            return self.ai_start(at, seen, replace);
        }
        // 改名的新名稱已經有人用：不做，也不用問。
        if let Work::Rename { item, .. } = &work
            && !seen.clashes.is_empty()
        {
            job.out
                .failed
                .push(failed_path(item.path.as_str(), "已經有同名的項目。"));
            return self.ai_end_idle(at);
        }
        if ready == 0 && seen.clashes.is_empty() {
            return self.ai_end_idle(at);
        }
        // 搬移或覆蓋，但每一項都不能做或只能略過：沒有可以問的。
        let none_to_do = |source: &str, replace: bool| {
            seen.refused.iter().any(|r| r.path == source)
                || skipping(&seen.clashes, source, replace)
        };
        // 併進去的資料夾裡沒有一個檔能傳：也沒有可以問的。
        let mut merged = false;
        let nothing = match &work {
            Work::Move { items, .. } => items.iter().all(|i| none_to_do(i.path.as_str(), replace)),
            Work::Upload { items, .. } if replace => items.iter().all(|p| {
                let source = p.to_string_lossy();
                if none_to_do(&source, replace) {
                    return true;
                }
                let empty = merged_with_nothing_new(&seen.clashes, &seen.inside, &source);
                // 裡面還有子資料夾：可能有遠端沒有的空資料夾要建。
                merged |= empty
                    && seen
                        .inside
                        .iter()
                        .any(|i| i.path == source && i.folders > 1);
                empty
            }),
            _ => false,
        };
        // 同名的全部略過，不蓋任何東西，不用問。
        if nothing && merged {
            return self.ai_start(at, seen, replace);
        }
        if nothing {
            for clash in &seen.clashes {
                job.out.skipped.push(clash.incoming.path.clone());
                if replace {
                    note_why(&mut job.out, clash, matches!(work, Work::Move { .. }));
                }
            }
            return self.ai_end_idle(at);
        }
        if matches!(job.approval, Approval::NotNeeded) {
            return self.ai_start(at, seen, replace);
        }
        // 正在停下來關閉：不再跳新的確認視窗。
        if self.files.stopping || self.net.closing {
            job.ticket.cancel();
            return self.ai_drop(at, None);
        }
        let card = confirm_card(job.ticket.id, &site, &seen, replace);
        job.step = Step::Confirm;
        job.approval = Approval::Waiting(Box::new(seen));
        job.ticket.set_status(JobStatus::WaitingUser);
        // 先放掉這次的檢查；確認之後重新查。
        let id = job.id;
        self.net.send(Command::Cancel { id });
        self.show_dialog(Dialog::AiConfirm(Box::new(card)), window, cx);
    }

    /// 開始做。同名的：覆蓋要使用者確認過；下載另外取名；其他略過。
    fn ai_start(&mut self, at: usize, seen: Seen, replace: bool) {
        // 取消之後不可以開始動手。
        if self.net.ai[at].ticket.cancelled() {
            return self.ai_drop(at, None);
        }
        let job = &mut self.net.ai[at];
        if !local_in_place(&seen.work) {
            return self.ai_drop(at, Some(MOVED.to_owned()));
        }
        let download = matches!(seen.work, Work::Download { .. });
        let mut decisions = Vec::new();
        for clash in &seen.clashes {
            decisions.push(if download {
                Decision::KeepBoth
            } else if replace && clash.cannot_replace.is_none() {
                Decision::Replace
            } else {
                job.out.skipped.push(clash.incoming.path.clone());
                if replace {
                    let moving = matches!(seen.work, Work::Move { .. });
                    note_why(&mut job.out, clash, moving);
                }
                Decision::Skip
            });
        }
        let id = job.id;
        job.step = Step::Run(seen.work);
        self.net.send(Command::Start { id, decisions });
    }

    /// 確認視窗按了「確定」或「取消」。只有畫面上的操作會走到這裡。
    pub(crate) fn confirm_ai(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Some(Dialog::AiConfirm(_))) {
            return;
        }
        let Some(Dialog::AiConfirm(card)) = self.end_dialog(window, cx) else {
            return;
        };
        self.answer_ai_confirm(card.job, yes, cx);
        // 重讀時可能連排著的其他工作一起結束了。
        self.close_stale_confirms(window, cx);
    }

    fn answer_ai_confirm(&mut self, ticket: u64, yes: bool, cx: &mut Context<Self>) {
        // 視窗開著（或排隊）的時候連線改指到別台、開關關掉或限制收緊：重讀後不做。
        if yes {
            self.reload_ai(cx);
        }
        let Some(at) = self
            .net
            .ai
            .iter()
            .position(|j| j.ticket.id == ticket && j.confirming())
        else {
            return;
        };
        if !yes {
            self.net.ai[at].ticket.cancel();
            return self.ai_drop(at, None);
        }
        let site = self.net.ai[at].site.clone();
        if self.net.ai[at].ticket.cancelled() {
            return self.ai_drop(at, None);
        }
        if let Approval::Waiting(seen) = &self.net.ai[at].approval
            && let Some(now) = self.settings.sites.iter().find(|s| s.id == site)
            && Destination::of(now) != seen.to
        {
            return self.ai_drop(at, Some(SITE_CHANGED.to_owned()));
        }
        if !self.define(&site) {
            return self.ai_drop(at, Some("這筆連線已經不在了。".to_owned()));
        }
        let Some(now) = self.site(&site).cloned() else {
            return self.ai_drop(at, Some("這筆連線已經不在了。".to_owned()));
        };
        if let Some(why) = self.ai_refusal(&now, &self.net.ai[at].want) {
            return self.ai_drop(at, Some(why));
        }
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        let Some((_, step)) = guarded_step(&job.want, &now) else {
            return;
        };
        let Approval::Waiting(seen) = std::mem::replace(&mut job.approval, Approval::NotNeeded)
        else {
            return;
        };
        job.approval = Approval::Given(seen);
        job.out = Transferred {
            site: job.out.site.clone(),
            ..Default::default()
        };
        job.id = next;
        job.step = step;
        job.ticket.set_status(JobStatus::Running);
        self.ai_send(at);
    }

    fn ai_listed(&mut self, at: usize, path: RemotePath, cx: &mut Context<Self>) {
        self.net.ai_live.insert(self.net.ai[at].site.clone());
        if matches!(self.net.ai[at].step, Step::Guard { .. }) {
            return self.ai_guarded(at);
        }
        let mut at = at;
        if matches!(self.net.ai[at].step, Step::List { .. }) {
            // 交出清單前看現在的開關與限制（可能是等密碼的時候改的）。
            let id = self.net.ai[at].id;
            self.reload_ai(cx);
            let Some(found) = self.net.ai.iter().position(|j| j.id == id) else {
                return;
            };
            at = found;
            let Some(site) = self.site(&self.net.ai[at].site).cloned() else {
                return self.ai_drop(at, Some("這筆連線已經不在了。".to_owned()));
            };
            if site.ai.root != self.net.ai[at].limit {
                return self.ai_relimit(at, &site);
            }
            if let Some(why) = self.ai_refusal(&site, &self.net.ai[at].want) {
                return self.ai_drop(at, Some(why));
            }
        }
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        match &mut job.step {
            Step::List {
                offset, entries, ..
            } => {
                let found = page(
                    job.out.site.clone(),
                    path.to_string(),
                    std::mem::take(entries),
                    *offset,
                );
                self.net.ai.remove(at).ticket.finish(Answer::Remote(found));
            }
            Step::Find {
                paths,
                parents,
                entries,
                items,
                ..
            } => {
                let Some(parent) = parents.pop_front() else {
                    return;
                };
                for wanted in paths
                    .iter()
                    .filter(|p| p.parent().as_ref() == Some(&parent))
                {
                    let found = entries.iter().find(|e| e.path.as_ref() == Some(wanted));
                    match found {
                        Some(found) => items.push(RemoteTarget {
                            path: wanted.clone(),
                            kind: found.kind,
                            size: found.size,
                            modified: found.modified.filter(|_| !found.approximate_time),
                        }),
                        None => job
                            .out
                            .failed
                            .push(failed_path(wanted.as_str(), "伺服器上沒有這個項目。")),
                    }
                }
                entries.clear();
                job.id = next;
                self.ai_found(at);
            }
            _ => {}
        }
    }

    /// 上一層列完一個：還有就列下一個，都列完就送去檢查。
    fn ai_found(&mut self, at: usize) {
        let job = &mut self.net.ai[at];
        let Step::Find {
            then,
            parents,
            items,
            ..
        } = &mut job.step
        else {
            return;
        };
        if parents.is_empty() {
            if items.is_empty() {
                // 確認過的東西不見了。
                if matches!(job.approval, Approval::Given(_)) {
                    return self.ai_drop(at, Some(CHANGED_AFTER.to_owned()));
                }
                return self.ai_end_idle(at);
            }
            let mut items = std::mem::take(items);
            if matches!(then, Then::Delete) {
                items = without_nested(items, &mut job.out.notes);
            }
            let work = match then {
                Then::Download(into) => Work::Download {
                    items,
                    into: std::mem::take(into),
                },
                Then::Rename(name) => Work::Rename {
                    item: items.remove(0),
                    name: std::mem::take(name),
                },
                Then::Delete => Work::Delete { items },
                Then::Move(into) => Work::Move {
                    items,
                    into: into.clone(),
                },
            };
            job.step = Step::Check(work);
        }
        self.ai_send(at);
    }

    fn ai_failed(
        &mut self,
        at: usize,
        kind: FailKind,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = self.net.next_id();
        let job = &mut self.net.ai[at];
        // 找不到或沒權限的是那一個資料夾，其他要處理的照做。
        if let Step::Find {
            paths,
            parents,
            entries,
            ..
        } = &mut job.step
            && matches!(kind, FailKind::NotFound | FailKind::Denied)
            && let Some(parent) = parents.pop_front()
        {
            for wanted in paths
                .iter()
                .filter(|p| p.parent().as_ref() == Some(&parent))
            {
                job.out
                    .failed
                    .push(failed_path(wanted.as_str(), ai_text(kind, &message)));
            }
            entries.clear();
            job.id = next;
            return self.ai_found(at);
        }
        let job = self.net.ai.remove(at);
        if !matches!(
            kind,
            FailKind::NotFound | FailKind::Denied | FailKind::Unsupported | FailKind::Other
        ) {
            self.net.ai_live.remove(&job.site);
        }
        match kind {
            FailKind::Cancelled => job.ticket.finish_cancelled(None),
            FailKind::IdentityChanged => {
                let why = ai_text(kind, &message);
                job.ticket.fail(format!("{why}沒有連線，AI 不能接受。"));
                self.identity_changed(job.site.clone(), message, window, cx);
            }
            _ => job.ticket.fail(ai_text(kind, &message)),
        }
    }

    fn ai_transferred(
        &mut self,
        at: usize,
        (items, left): (Vec<ItemReport>, Vec<String>),
        cancelled: bool,
        (resumable, from_start): (bool, bool),
        cx: &mut Context<Self>,
    ) {
        let mut job = self.net.ai.remove(at);
        self.say_left_behind(&job.title, &items, cx);
        let verb = job.verb();
        let deleting = matches!(job.want, AiWork::RemoteDelete { .. });
        let mut done = Vec::new();
        let mut unsure = false;
        // 關閉檔案總管時停下來的，或引擎不在了（沒有項目可指）。
        let mut lost_track = self.net.closing && cancelled;
        for item in items {
            unsure |= matches!(item.state, ItemState::Uncertain { .. });
            lost_track |= item.source.is_empty() && unsure;
            let failed = |reason: String| {
                (!job.out.failed.iter().any(|f| f.path == item.source))
                    .then(|| failed_path(item.source.clone(), reason))
            };
            match item.state {
                ItemState::Done { now } => {
                    done.push((
                        RemotePath::parse(&item.source),
                        now.as_deref().and_then(RemotePath::parse),
                    ));
                    if deleting {
                        job.out.outputs.push(item.source);
                    } else {
                        job.out.outputs.extend(now);
                    }
                }
                // 取消時沒做到的也是 `Skipped`，那不是「已經有同名的」。
                ItemState::Skipped => {
                    if cancelled {
                        // 本來就列在略過的不再算一次沒做。
                        if verb.is_some() && !job.out.skipped.contains(&item.source) {
                            let found = failed("已經取消，這一項沒有做。".to_owned());
                            job.out.failed.extend(found);
                        }
                    } else if !job.out.skipped.contains(&item.source) {
                        job.out.skipped.push(item.source.clone());
                    }
                }
                ItemState::Failed { message, kind } => {
                    // 留下東西的用固定的說法，不帶原因的原文。
                    let said = item.brief.unwrap_or_else(|| ai_text(kind, &message));
                    // 搬好、傳好了，只是舊檔備份或暫存檔刪不掉：不算失敗，AI 才不會再做一次。
                    // 整則都是這種時引擎才用這兩句開頭。
                    let whole = message.starts_with(MOVED_BUT) || message.starts_with(UPLOADED_BUT);
                    if whole
                        && let Step::Run(work) = &job.step
                        && let Some(new) = placed_at(work, &item.source)
                    {
                        job.out.outputs.push(new.to_string());
                        job.out.notes.push(format!("{said}　新位置：{new}"));
                        done.push((RemotePath::parse(&item.source), Some(new)));
                        continue;
                    }
                    let found = failed(match verb {
                        Some(verb) if denied(&message) => format!("這個帳號不能{verb}。{said}"),
                        _ => said,
                    });
                    job.out.failed.extend(found);
                }
                ItemState::Uncertain { message } => {
                    let said = item.brief.unwrap_or_else(|| plain(&message));
                    let found = failed(format!("不確定有沒有完成：{said}"));
                    job.out.failed.extend(found);
                }
            }
        }
        // 刪資料夾做到一半：還在的一項一項列出來（超過上限看 `failed_total`）。
        let why = if unsure {
            "不確定有沒有刪掉。"
        } else {
            "還在，沒有刪掉。"
        };
        let listed: std::collections::HashSet<String> =
            job.out.failed.iter().map(|f| f.path.clone()).collect();
        job.out.failed.extend(
            left.into_iter()
                .filter(|path| !listed.contains(path))
                .map(|path| failed_path(path, why)),
        );
        if lost_track {
            job.out.notes.insert(0, UNSURE.to_owned());
        }
        if resumable {
            let mut note = "有做到一半的檔案留著，再做一次同樣的要求會接著傳。".to_owned();
            if from_start {
                note.push_str("直接上傳的檔案要從頭傳。");
            }
            job.out.notes.insert(0, note);
        }
        finish(&job, cancelled);
        let Step::Run(work) = &job.step else {
            return;
        };
        // 改掉的東西：看著它的分頁跟過去。
        let followed = if matches!(
            work,
            Work::Rename { .. } | Work::Move { .. } | Work::Delete { .. }
        ) {
            self.follow_moved(&job.site, &done)
        } else {
            Vec::new()
        };
        // 使用者正看著有變動的資料夾：重新整理那一欄（分頁與位置不變）。
        if !self.net.live.contains(&job.site) {
            return;
        }
        let folders: Vec<RemotePath> = match work {
            Work::Upload { into, .. } => vec![into.clone()],
            Work::Rename { item, .. } => item.path.parent().into_iter().collect(),
            Work::Delete { items } => items.iter().filter_map(|i| i.path.parent()).collect(),
            Work::Move { items, into } => items
                .iter()
                .filter_map(|i| i.path.parent())
                .chain([into.clone()])
                .collect(),
            _ => return,
        };
        let looking: Vec<_> = folders
            .into_iter()
            .map(|folder| site::location(&job.site, Some(folder)))
            .collect();
        let panes: Vec<u64> = self
            .panes
            .keys()
            .copied()
            .filter(|&id| self.is_visible(id))
            // 跟著換位置的欄也要列（背景分頁切回來時會自己列）。
            .filter(|&id| {
                followed.contains(&id)
                    || self
                        .ws
                        .pane_by_id(id)
                        .is_some_and(|p| looking.contains(&p.location))
            })
            .collect();
        for id in panes {
            self.reload(id, cx);
        }
    }

    /// 斷線了：還沒動手的不會再有回覆。傳輸中的引擎會回報結果；
    /// 等使用者確認的不受影響，按了確定會重新連線。
    pub(crate) fn ai_site_lost(&mut self, site: &str, kind: FailKind) {
        self.net.ai_live.remove(site);
        while let Some(at) = self
            .net
            .ai
            .iter()
            .position(|j| j.site == site && !j.running() && !j.confirming())
        {
            self.ai_drop(at, Some(lost_text(kind)));
        }
    }

    /// 連線改指到別台了：還沒動手的（含等確認的）不做；做到一半的引擎會停，結果裡講清楚。
    pub(crate) fn ai_site_changed(&mut self, site: &str) {
        self.net.ai_live.remove(site);
        while let Some(at) = self
            .net
            .ai
            .iter()
            .position(|j| j.site == site && !j.running())
        {
            self.ai_drop(at, Some(SITE_CHANGED.to_owned()));
        }
        for job in self.net.ai.iter_mut().filter(|j| j.site == site) {
            job.out.notes.push(STOPPED_BY_CHANGE.to_owned());
        }
    }

    /// 要停下來關閉了：等確認的（開著的或排隊的）一起取消。
    pub(crate) fn cancel_ai_confirms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(at) = self.net.ai.iter().position(AiTransfer::confirming) {
            self.net.ai[at].ticket.cancel();
            self.ai_drop(at, None);
        }
        self.close_stale_confirms(window, cx);
    }

    /// 引擎已經關了，還沒回報的不會再有結果。
    pub(crate) fn ai_close_unfinished(&mut self) {
        for job in std::mem::take(&mut self.net.ai) {
            if job.running() {
                job.ticket.fail(format!("關閉檔案總管時還沒做完。{UNSURE}"));
            } else {
                job.ticket.finish_cancelled(None);
            }
        }
    }

    /// 有沒有 AI 工作正在用這個連線。
    pub(crate) fn ai_waits_for(&self, site: &str) -> bool {
        self.net
            .ai
            .iter()
            .any(|j| j.site == site && !j.ticket.cancelled())
    }

    /// 要使用者回答：這條連線上的 AI 工作都在等。
    pub(crate) fn ai_asking(&self, site: &str) {
        for job in self.net.ai.iter().filter(|j| j.site == site) {
            job.ticket.set_status(JobStatus::WaitingUser);
        }
    }

    fn asks_for(&self, site: &str) -> Vec<u64> {
        self.files
            .dialog
            .iter()
            .chain(&self.files.waiting)
            .filter_map(|d| match d {
                Dialog::Ask(form) if form.site == site => Some(form.ask),
                _ => None,
            })
            .collect()
    }

    /// 處理取消、更新狀態。回傳還有沒有 AI 的遠端工作。
    pub(crate) fn ai_net_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut stopped = Vec::new();
        let mut at = 0;
        while at < self.net.ai.len() {
            let job = &self.net.ai[at];
            if !job.ticket.cancelled() || job.cancelling {
                at += 1;
                continue;
            }
            stopped.push(job.site.clone());
            if job.running() {
                self.net.send(Command::Cancel { id: job.id });
                self.net.ai[at].cancelling = true;
                at += 1;
            } else {
                self.ai_drop(at, None);
            }
        }
        self.close_stale_confirms(window, cx);
        // 沒有人在等回答了：詢問視窗一起收掉。
        for site in stopped {
            if self.ai_waits_for(&site) || self.net.user_wants(&site) {
                continue;
            }
            let asks = self.asks_for(&site);
            if !asks.is_empty() {
                for ask in asks {
                    self.net.send(Command::Answer {
                        ask,
                        answer: Reply::Cancel,
                    });
                }
                self.close_remote_dialogs(&site, window, cx);
            }
        }
        for job in &self.net.ai {
            job.ticket.set_status(
                if job.confirming() || !self.asks_for(&job.site).is_empty() {
                    JobStatus::WaitingUser
                } else {
                    JobStatus::Running
                },
            );
        }
        if !self.net.ai.is_empty() {
            cx.notify();
        }
        !self.net.ai.is_empty()
    }

    /// 工作已經沒了（AI 取消、「AI 連線」關掉）：它的確認視窗一起收掉。
    pub(crate) fn close_stale_confirms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting: Vec<u64> = self
            .net
            .ai
            .iter()
            .filter(|j| j.confirming())
            .map(|j| j.ticket.id)
            .collect();
        let stale = |d: &Dialog| matches!(d, Dialog::AiConfirm(c) if !waiting.contains(&c.job));
        self.files.waiting.retain(|d| !stale(d));
        if self.files.dialog.as_ref().is_some_and(stale) {
            self.end_dialog(window, cx);
        }
    }

    /// 傳輸清單上的「取消」。
    pub(crate) fn cancel_ai_transfer(&mut self, id: u64) {
        if let Some(job) = self.net.ai.iter().find(|j| j.ticket.id == id) {
            job.ticket.cancel();
        }
    }

    /// 讓測試看得到 AI 的遠端工作。
    #[doc(hidden)]
    pub fn ai_remote_jobs(&self) -> Vec<std::sync::Arc<AiJob>> {
        self.net.ai.iter().map(|j| j.ticket.0.clone()).collect()
    }
}

/// 伺服器或引擎說的是「沒有權限」。
fn denied(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    message.contains("沒有權限") || lower.contains("denied") || lower.contains("permission")
}

/// 搬移、上傳的這一項現在在伺服器上的哪裡。
fn placed_at(work: &Work, source: &str) -> Option<RemotePath> {
    match work {
        Work::Move { into, .. } => into.join(RemotePath::parse(source)?.name()?),
        Work::Upload { into, .. } => into.join(Path::new(source).file_name()?.to_str()?),
        _ => None,
    }
}

/// 要讀寫的本機位置現在還是不是核對過的那一個。
fn local_in_place(work: &Work) -> bool {
    match work {
        Work::Upload { items, .. } => items.iter().all(|path| in_place(path)),
        Work::Download { into, .. } => in_place(into),
        // 只動伺服器上的東西。
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn a_lost_connection_is_described_by_its_kind() {
        assert!(lost_text(FailKind::Certificate).contains("憑證"));
        assert!(lost_text(FailKind::Encryption).contains("加密"));
        assert!(lost_text(FailKind::Unreachable).contains("可以再試一次"));
    }

    fn facts_of(path: &str, folder: bool) -> Facts {
        Facts {
            path: path.to_owned(),
            folder,
            size: (!folder).then_some(1),
            modified: None,
        }
    }

    fn clash(incoming: (&str, bool), folder_there: bool, why: Option<&str>) -> Clash {
        Clash {
            incoming: facts_of(incoming.0, incoming.1),
            existing: facts_of("/remote", folder_there),
            cannot_replace: why.map(str::to_owned),
        }
    }

    #[::core::prelude::v1::test]
    fn a_merge_with_only_stuck_files_has_nothing_to_send() {
        let inside = [Inside {
            path: r"C:\a".into(),
            files: 2,
            folders: 1,
            digest: 0,
        }];
        let stuck = |name: &str| clash((name, false), true, Some("不能"));
        let both = [stuck(r"C:\a\x"), stuck(r"C:\a\y")];
        assert!(merged_with_nothing_new(&both, &inside, r"C:\a"));
        // 有一個檔是新的，或可以取代：照樣要問。
        assert!(!merged_with_nothing_new(&both[..1], &inside, r"C:\a"));
        let replaceable = [both[0].clone(), clash((r"C:\a\y", false), false, None)];
        assert!(!merged_with_nothing_new(&replaceable, &inside, r"C:\a"));
    }

    #[::core::prelude::v1::test]
    fn a_file_hitting_a_folder_is_not_told_to_upload_what_is_inside() {
        let mut out = Transferred::default();
        note_why(
            &mut out,
            &clash((r"C:\a", false), true, Some("一邊是檔案")),
            false,
        );
        assert_eq!(out.notes, ["一邊是檔案"]);
        note_why(&mut out, &clash((r"C:\b", true), true, Some("不能")), false);
        assert!(out.notes[1].contains("裡面的項目上傳"), "{:?}", out.notes);
    }
}
