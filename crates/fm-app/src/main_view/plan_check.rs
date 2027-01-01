//! 開表前看壓縮檔，與做每一步之前用現在的磁碟重算（同一個 `Sheet`）：跟使用者同意的
//! 一樣就做，不一樣就把看到什麼、照做會怎樣寫成一句話。全部在背景跑。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fm_core::ai_plan::{Plan, PlanKind};
use fm_core::archive::{Archives, NameEncoding};
use fm_core::plan_disk::on_disk;
use fm_core::plan_sheet::{Contents, Facts, Past, Sheet, Table};
use fm_core::t;

use super::plan_known::{Known, Own, needs_inside, reads_inside};
use super::plan_words::{Found, question};

pub(super) type Lister = Option<Arc<dyn Archives>>;

/// 壓縮檔解開會有什麼；看不到（要密碼、太大、壞了）是 `None`。
async fn contents(archives: &Lister, archive: &str) -> Option<Contents> {
    let archives = archives.as_ref()?;
    let listed = archives.list(Path::new(archive), Vec::new(), NameEncoding::Auto, false);
    let listing = listed.recv().await.ok()?.ok()?;
    listing
        .need
        .is_none()
        .then(|| fm_win::unpacked(&listing.entries))
}

/// 開表：看得到的壓縮檔先看裡面，再照全部勾著算表。`startup`：哪幾步會寫進「啟動」資料夾。
pub(super) async fn open(
    plan: Plan,
    startup: Vec<bool>,
    archives: Lister,
) -> Result<(Sheet, Known), String> {
    let mut facts = Facts::new(plan.steps.len());
    for (at, step) in plan.steps.iter().enumerate() {
        facts.direct[at] = step.kind == PlanKind::Extract && startup.get(at) == Some(&true);
        let into = step.into.as_deref().map(Path::new);
        let into = match step.kind {
            PlanKind::Compress => into.and_then(Path::parent),
            _ => into,
        };
        facts.keep[at] = into
            .filter(|_| step.replace)
            .and_then(fm_win::no_replace_in);
    }
    let first = Sheet::open(plan.clone(), facts.clone()).map_err(|e| e.message())?;
    for (at, archive) in first.archives() {
        facts.contents[at] = contents(&archives, &archive).await;
    }
    // 列不出名稱就不能請使用者同意放進「啟動」資料夾。
    let listed = |at: usize| {
        facts.contents[at]
            .as_ref()
            .is_some_and(|c| c.tops().count() > 0)
    };
    if (0..plan.steps.len()).any(|at| facts.direct[at] && !listed(at)) {
        return Err(t!(app_ai::startup_unlisted).to_owned());
    }
    let sheet = Sheet::open(plan, facts).map_err(|e| e.message())?;
    let known = Known::of(&sheet);
    Ok((sheet, known))
}

/// 要核對的一步，與到現在為止的狀況。
pub(super) struct Check {
    pub sheet: Arc<Sheet>,
    pub facts: Facts,
    pub past: Past,
    /// 使用者同意的。
    pub table: Table,
    pub at: usize,
    pub known: Known,
    /// 上一步自己動了什麼。
    pub own: Own,
    pub archives: Lister,
    /// 名稱有人用這件事問過了：照做得成的做。
    pub asked: bool,
    /// 引擎說遠端已經有的。
    pub remote: Vec<String>,
    /// 前面做完的，實際位置跟表上不一樣：（表上的、實際的）。
    pub strayed: Vec<(String, String)>,
}

pub(super) struct Checked {
    pub facts: Facts,
    pub known: Known,
    /// 用現在的磁碟重算的。
    pub table: Table,
    /// 要問使用者的話；`None` 是跟同意的一樣。
    pub question: Option<String>,
    /// 來源不在了，做不下去。
    pub gone: Option<PathBuf>,
}

pub(super) async fn check(check: Check) -> Checked {
    let Check {
        sheet,
        mut facts,
        past,
        table: old,
        at,
        mut known,
        own,
        archives,
        asked,
        remote,
        strayed,
    } = check;
    let step = &sheet.plan().steps[at];
    let kind = step.kind;
    let inside = needs_inside(&sheet, at);
    known.settle(&own, inside);
    let was = &old.steps[at];
    let mut found = Found {
        remote,
        strayed,
        ..Found::default()
    };
    let again = |facts: &Facts| sheet.again(facts, &past, &old, &on_disk);
    let mut now = again(&facts);
    // 前面的步驟可能把目的資料夾搬到別的磁碟了。
    if let Some(into) = now.steps[at].into.as_deref().filter(|_| step.replace) {
        let keep = fm_win::no_replace_in(Path::new(into));
        if keep.is_some() != facts.keep[at].is_some() {
            facts.keep[at] = keep;
            now = again(&facts);
        }
    }

    let archive = now.steps[at].items.first().filter(|row| row.on);
    let archive = archive.and_then(|row| row.from.clone());
    if let Some(archive) = archive.filter(|_| kind == PlanKind::Extract) {
        let made = sheet.original(at, 0).is_none();
        let stale = known.changed(&archive, false);
        if stale || made && !facts.late[at] {
            facts.contents[at] = contents(&archives, &archive).await;
            facts.late[at] = made && facts.contents[at].is_some();
            if stale {
                known.look(&archive, false);
                found.archive = Some(archive);
                // 表上那份清單不作數了：一個都不取代。
                facts.hold[at] = true;
            }
            now = again(&facts);
        }
    } else if !kind.remote_source() {
        for row in now.steps[at].items.iter().filter(|row| row.on) {
            let deep = reads_inside(kind);
            let Some(from) = row.from.as_ref().filter(|f| known.changed(f, deep)) else {
                continue;
            };
            found.changed.push(from.clone());
            known.look(from, inside);
        }
    }

    for path in now.steps[at].replaces() {
        if known.changed(path, false) {
            found.replaced.push(path.to_owned());
            known.look(path, false);
        }
    }
    found.first = was.changes(&now.steps[at]);
    if let Some(lost) = found.first.lost.first() {
        return Checked {
            gone: Some(PathBuf::from(lost)),
            facts,
            known,
            table: now,
            question: None,
        };
    }
    let first = &found.first;
    if was.unknown && facts.late[at] && !facts.hold[at] && !first.replaces.is_empty() {
        // 這時才看得到裡面有什麼：列出來問，照做就取代。
        found.late.clone_from(&first.replaces);
        for path in &found.late {
            known.look(path, false);
        }
    } else {
        let puts = matches!(
            kind,
            PlanKind::Move | PlanKind::Compress | PlanKind::Extract
        );
        let more =
            !found.replaced.is_empty() || !first.replaces.is_empty() || !first.merges.is_empty();
        let folder = kind == PlanKind::NewFolder && first.named.iter().any(|(_, folder)| *folder);
        if !facts.hold[at] && (puts && more || folder) {
            facts.hold[at] = true;
            now = again(&facts);
        }
    }
    if asked {
        found.first.named.clear();
    }
    let said = question(&sheet, at, &old, &now, &found);
    Checked {
        facts,
        known,
        table: now,
        question: (!said.is_empty()).then_some(said),
        gone: None,
    }
}
