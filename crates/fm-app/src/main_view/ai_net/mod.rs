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

use fm_core::t;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use fm_core::ai_job::{AiJob, AiTicket, JobProgress, JobStatus};
use fm_core::format::{size_text, visible};
use fm_core::net::{
    Answer as Reply, Clash, Command, Decision, Event, Facts, FailKind, Inside, ItemReport,
    ItemState, Login, Protocol, Refused, RemoteEntry, RemoteKind, RemotePath, RemoteTarget, Site,
    Work, WorkProgress, ai_text, starts_moved_but, starts_uploaded_but,
};
use fm_core::remote::{
    AiWork, Answer, FailedPath, NewSite, Refusal, RemoteItem, RemotePage, SiteAdded, SiteList,
    SiteRef, SiteView, Transferred,
};
use fm_core::site;
use gpui_kit::*;

use super::ai_jobs::{MOST, MOST_NOTES, in_place, moved};
use super::files::Dialog;
use super::net_work::describe;
use super::{Main, local_time_text};

/// 清單一頁最多幾項、路徑合計最多幾個字（跟看壓縮檔一樣）。
const PAGE_ITEMS: usize = 200;
const PAGE_CHARS: usize = 20_000;
/// 列清單超過這麼久才列在傳輸清單。
const SHOW_AFTER: Duration = Duration::from_secs(1);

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
        _ => t!(app_ai::try_again).to_owned(),
    };
    t!(app_ai::connection_lost(&why))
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
            Protocol::Auto => t!(app_ai::protocol_auto),
            Protocol::Sftp => "SFTP",
            Protocol::FtpsExplicit => "FTPS",
            Protocol::FtpsImplicit => t!(app_ai::protocol_ftps_implicit),
            Protocol::Ftp => t!(app_ai::protocol_ftp),
        };
        // IPv6 位址自己就有冒號。
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.clone()
        };
        if *port == 0 {
            return t!(app_ai::server_line_auto(protocol, user, &host));
        }
        t!(app_ai::server_line(protocol, user, &host, *port))
    }
}

/// 「AI 正在上傳」那一列。按了關閉才收掉。
pub struct AiNotice {
    pub site: String,
    pub name: String,
    pub files: u64,
    /// 開始上傳的時間（寫法同 AI 動作紀錄）。
    pub since: String,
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
    /// 在等使用者確認第一次使用 AI 新增的連線：視窗上寫的是哪一台。確認前不連線。
    first_use: Option<Destination>,
    /// 這一步是照哪一個限定資料夾排的（清單交出去之前比對）。
    limit: String,
    /// 整個計畫的一步：表上寫的名稱。單獨做的是 `None`。
    exact: Option<ExactNames>,
}

/// 整個計畫的上傳、下載：照表上的名稱放，有同名的就一個都不傳，讓計畫停下來問。
#[derive(Clone, Default)]
pub(crate) struct ExactNames {
    /// （來源，放到目的資料夾時的名稱）。
    pub names: Vec<(String, String)>,
    /// 撞到的現有東西，完整路徑。
    pub taken: Arc<Mutex<Vec<String>>>,
    /// 只看名稱有沒有人用，不傳。
    pub probe: bool,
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
            AiWork::RemoteRename { .. } => Some(t!(app_ai::verb_rename)),
            AiWork::RemoteDelete { .. } => Some(t!(app_ai::verb_delete)),
            AiWork::RemoteMove { .. } => Some(t!(app_ai::verb_move)),
            AiWork::RemoteUpload { replace: true, .. } => Some(t!(app_ai::verb_overwrite)),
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
    // 計畫的一步：實際路徑全部要拿到。
    if job.exact.is_none() {
        out.outputs.truncate(MOST);
    }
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

mod card;
mod events;
mod flow;
mod sites;
mod state;

use card::*;

/// 伺服器或引擎說的是「沒有權限」。
fn denied(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    // 引擎的英文說法一定含下面兩個字之一。
    message.contains("沒有權限") // i18n-ok: 認引擎的中文說法
        || lower.contains("denied")
        || lower.contains("permission")
}

/// 搬移、上傳的這一項現在在伺服器上的哪裡。
fn placed_at(work: &Work, exact: Option<&ExactNames>, source: &str) -> Option<RemotePath> {
    let named = exact.and_then(|e| e.names.iter().find(|(from, _)| from == source));
    match work {
        Work::Move { into, .. } => into.join(RemotePath::parse(source)?.name()?),
        Work::Upload { into, .. } => match named {
            Some((_, name)) => into.join(name),
            None => into.join(Path::new(source).file_name()?.to_str()?),
        },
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
