//! 第一個要求：決定能不能分段、多大、是不是同一個檔，需要時建立暫存檔。

use std::io::Read;
use std::os::windows::fs::FileExt;
use std::time::Duration;

use super::transfer::Stream;
use super::worker::{Answer, Target, Whole, classify, is_page, packed, unpack};
use super::{Job, OFFLINE_TRIES, Open, Stop, failed, too_big};
use crate::disk;
use crate::headers::{self, Validator};
use crate::name;
use crate::net::{Response, fetch};
use crate::plan::{self, Range};
use crate::progress::{self, Progress};
use crate::url::{Url, percent_decode};

const TRIES: u32 = 5;
const LONGEST_WAIT: u64 = 600;

/// 能不能接著上次。
struct Resume {
    validator: Validator,
    total: u64,
    done: Vec<Range>,
}

fn resumable(saved: &Progress) -> Option<Resume> {
    let total = saved.total?;
    let done = plan::merge(saved.done.clone(), total);
    let validator = saved.validator.clone()?;
    (!done.is_empty()).then_some(Resume {
        validator,
        total,
        done,
    })
}

/// 第一段還缺的起點；都有了就是 `None`。
fn first_gap(resume: &Resume) -> Option<u64> {
    match resume.done.first() {
        Some(&(0, end)) => (end < resume.total).then_some(end),
        _ => Some(0),
    }
}

pub(super) fn start(job: &mut Job, existing: Option<Open>) -> Result<(Open, Option<Stream>), Stop> {
    let resume = existing.as_ref().and_then(|o| resumable(&o.saved));
    match (existing, resume) {
        (Some(open), Some(resume)) => again(job, open, resume),
        (existing, _) => fresh(job, existing).map(|(o, s)| (o, Some(s))),
    }
}

/// 有進度可以接：帶 `If-Range` 要缺的部分。
fn again(job: &mut Job, open: Open, resume: Resume) -> Result<(Open, Option<Stream>), Stop> {
    job.record.total = Some(resume.total);
    job.record.done = resume.done.iter().map(|r| r.1 - r.0).sum();
    let Some(from) = first_gap(&resume) else {
        return Ok((open, None));
    };
    // 不是稀疏檔的暫存檔可能已經占到很後面，那些不用再跟磁碟要。
    let taken = disk::allocated(&open.temp)
        .unwrap_or(0)
        .max(job.record.done);
    job.check_space(resume.total.saturating_sub(taken))?;
    if job.record.retarget || resume.validator == Validator::Size {
        return another_source(job, open, resume, from);
    }
    let validator = resume.validator.clone();
    let (response, url, answer) = ask(job, Some(from), validator.guard())?;
    // 下載到一半才變成網頁（多半是登入過期）：不接進檔案，也不當成「換過了」。
    let page = is_page(&response) && !downloads_a_page(job);
    if page && !job.record.web_ok {
        return Err(Stop::WebPage);
    }
    match answer {
        Answer::Partial(range) => {
            let same = headers::same_version(
                &validator,
                response.header("etag"),
                response.header("last-modified"),
            );
            if !same || range.total != resume.total {
                return Err(Stop::Changed);
            }
            if range.start != from || range.end + 1 != range.total {
                return Err(Stop::Failed(fm_core::download::Note::BadRange.code()));
            }
            let stream = Stream {
                response,
                url,
                total: Some(resume.total),
                validator: Some(validator),
                done: resume.done,
                clean_end: true,
                unpacked: false,
            };
            Ok((open, Some(stream)))
        }
        Answer::Full => Err(refused(&validator, &response, resume.total)),
        Answer::Unsatisfiable => Err(Stop::Changed),
    }
}

/// 內容比對用的一小段。
const SAMPLE: u64 = 64 * 1024;

/// 換了網址：大小要一樣，而且抽查一小段已經下載的內容要相同（`ETag`／`Last-Modified`
/// 對得上也照比）。兩邊的驗證資訊不一樣、內容那段卻相同：讓使用者決定。
fn another_source(
    job: &mut Job,
    open: Open,
    resume: Resume,
    from: u64,
) -> Result<(Open, Option<Stream>), Stop> {
    let (response, url, answer) = ask(job, Some(from), None)?;
    if is_page(&response) && !downloads_a_page(job) && !job.record.web_ok {
        return Err(Stop::WebPage);
    }
    let different = |job: &mut Job| {
        job.record.note = Some(fm_core::download::Note::NotSameFile.code());
        Stop::Changed
    };
    let Answer::Partial(range) = answer else {
        // 大小一樣、但新網址不給從中間接：照實說。
        let length = response.header("content-length").and_then(headers::number);
        return Err(match length == Some(resume.total) {
            true => Stop::Failed(fm_core::download::Note::ResumeRefused.code()),
            false => different(job),
        });
    };
    if range.total != resume.total {
        return Err(different(job));
    }
    if range.start != from || range.end + 1 != range.total {
        return Err(Stop::Failed(fm_core::download::Note::BadRange.code()));
    }
    let etag = response.header("etag");
    let modified = response.header("last-modified");
    let now = headers::validator(etag, modified, response.header("date"));
    let same = if resume.validator != Validator::Size
        && headers::same_version(&resume.validator, etag, modified)
    {
        Some(true)
    } else {
        match (&resume.validator, &now) {
            (Validator::Etag(_), Some(Validator::Etag(_)))
            | (Validator::LastModified(_), Some(Validator::LastModified(_))) => Some(false),
            _ => None,
        }
    };
    // 一個位元組都還沒下載的沒有東西可比。
    let (response, url) = if same == Some(true) && resume.done.is_empty() {
        (response, url)
    } else {
        // 有的網站一次只給一條連線：抽查前先放掉第一條。
        drop(response);
        if !sample_matches(job, &url, &open, &resume)? {
            return Err(different(job));
        }
        if same == Some(false) && !job.record.accept {
            job.record.note = Some(fm_core::download::Note::CantTell.code());
            return Err(Stop::Unsure);
        }
        let (response, url, answer) = ask(job, Some(from), None)?;
        match answer {
            Answer::Partial(r) if r == range => (response, url),
            _ => return Err(Stop::Failed(fm_core::download::Note::BadRange.code())),
        }
    };
    let validator = now.unwrap_or(Validator::Size);
    job.record.retarget = false;
    job.record.accept = false;
    // 新的驗證資訊馬上記下，中途關掉下次才接得起來。
    let kept = Progress {
        seq: open.saved.seq + 1,
        temp: job.record.files.as_ref().map(|f| f.temp_id),
        total: Some(resume.total),
        validator: Some(validator.clone()),
        done: resume.done.clone(),
    };
    progress::save(job.env.disk.as_ref(), &open.progress, &kept)
        .map_err(|e| failed(fm_core::download::Note::WriteProgress, &e))?;
    let stream = Stream {
        response,
        url,
        total: Some(resume.total),
        validator: Some(validator),
        done: resume.done,
        clean_end: true,
        unpacked: false,
    };
    Ok((open, Some(stream)))
}

/// 要已經下載過的最後一小段回來比。只有內容不一樣才是「不是同一個」；
/// 伺服器忙、拒絕、不給這一段都是這次失敗，可以再試。
fn sample_matches(job: &mut Job, from: &Url, open: &Open, resume: &Resume) -> Result<bool, Stop> {
    let longest = resume.done.iter().max_by_key(|r| r.1 - r.0);
    let Some(&(start, end)) = longest else {
        return Ok(false);
    };
    let at = end - (end - start).min(SAMPLE);
    let target = Target {
        url: from.clone(),
        range: Some(format!("bytes={at}-{}", end - 1)),
        if_range: None,
    };
    let transport = job.env.transport.clone();
    let got = job.blocking(move || -> Result<Vec<u8>, String> {
        let (response, _) =
            fetch(transport.as_ref(), &target.url, &target.headers()).map_err(|e| e.message)?;
        match classify(&response) {
            Ok(Answer::Partial(r)) if r.start == at && r.end + 1 == end => {}
            Ok(Answer::Partial(_)) => return Err(fm_core::download::Note::BadRange.code()),
            Ok(_) => return Err(fm_core::download::Note::ResumeRefused.code()),
            Err(problem) => return Err(problem.message),
        }
        let mut data = vec![0u8; (end - at) as usize];
        let mut body = response.body;
        body.read_exact(&mut data)
            .map_err(|_| fm_core::download::Note::ShortData.code())?;
        Ok(data)
    })?;
    let theirs = got.map_err(Stop::Failed)?;
    let mut ours = vec![0u8; theirs.len()];
    let mut read = 0;
    while read < ours.len() {
        let n = open
            .temp
            .seek_read(&mut ours[read..], at + read as u64)
            .map_err(|e| failed(fm_core::download::Note::ReadTemp, &e))?;
        if n == 0 {
            return Ok(false);
        }
        read += n;
    }
    Ok(ours == theirs)
}

/// 依類型分資料夾：第一次知道檔名時決定放哪。
fn sort_into_folder(job: &mut Job, stream: &Stream) -> Result<(), Stop> {
    let Some(sort) = &job.record.sort else {
        return Ok(());
    };
    let Some(folder) = sort.folder(&wanted_name(stream)).cloned() else {
        return Ok(());
    };
    std::fs::create_dir_all(&folder)
        .map_err(|e| Stop::Failed(fm_core::download::Note::SortFolder(e.to_string()).code()))?;
    job.real = disk::destination(&folder).map_err(Stop::Failed)?;
    job.volume = job
        .env
        .disk
        .volume(&job.real)
        .map_err(|_| Stop::Failed(fm_core::download::Note::NoDiskInfo.code()))?;
    job.record.folder = folder;
    job.record.note = job.one_at_a_time();
    Ok(())
}

/// 續傳卻拿到整份：同一個檔就是伺服器這次不肯分段，否則是換檔了。
fn refused(validator: &Validator, response: &Response, total: u64) -> Stop {
    let same = headers::same_version(
        validator,
        response.header("etag"),
        response.header("last-modified"),
    );
    if same && response.header("content-length").and_then(headers::number) == Some(total) {
        Stop::Failed(fm_core::download::Note::ResumeRefused.code())
    } else {
        Stop::Changed
    }
}

/// 從頭開始（也用在沒辦法續傳的舊下載：清掉自己的暫存檔）。
fn fresh(job: &mut Job, existing: Option<Open>) -> Result<(Open, Stream), Stop> {
    let (mut response, mut url, mut answer) = ask(job, Some(0), None)?;
    let whole = matches!(answer, Answer::Partial(r) if r.start == 0 && r.end + 1 == r.total);
    if !whole && !matches!(answer, Answer::Full) {
        // 空檔案回 416；只回前面一截的伺服器也改用不分段的要求。
        (response, url, answer) = ask(job, None, None)?;
        if !matches!(answer, Answer::Full) {
            return Err(Stop::Failed(fm_core::download::Note::BadRange.code()));
        }
    }
    let mut stream = describe(response, url, answer);
    // 在動到舊暫存檔之前先問。壓縮過的登入頁也是網頁，先認出來再看壓縮。
    // 已經下載一部分的檔案，拿到網頁（多半是登入過期）一律停下來，不蓋掉。
    let refused = if existing.is_some() && job.record.done > 0 {
        is_page(&stream.response) && !job.record.web_ok && !downloads_a_page(job)
    } else {
        unwanted_page(job, &stream.response, &stream.url)
    };
    if refused {
        // 有下載到一半的：名稱與進度都照舊。
        if existing.is_none() {
            // 詢問時顯示使用者原本要的名稱，不是轉過去那一頁的。
            job.record.name = name::choose(None, &job.url.last_segment(), None);
            job.record.done = 0;
        }
        return Err(Stop::WebPage);
    }
    // 拿到的是真正的檔案：之前答應存網頁的事不留著。
    job.record.web_ok &= is_page(&stream.response);
    if unpack(&mut stream.response, &stream.url) {
        // 解開後的大小不知道，也不能分段。
        stream.unpacked = true;
        stream.total = None;
        stream.validator = None;
        stream.clean_end = true;
    }
    reject_compressed(&stream)?;
    job.record.done = 0;
    job.record.retarget = false;
    job.record.accept = false;
    if existing.is_none() {
        sort_into_folder(job, &stream)?;
    }
    // 放不下的大小在建立暫存檔之前就說。
    if let Some(total) = stream.total
        && job.volume.max_file.is_some_and(|max| total > max)
    {
        return Err(Stop::Failed(too_big(Some(total))));
    }
    let open = match existing {
        Some(open) => {
            open.temp
                .set_len(0)
                .map_err(|e| failed(fm_core::download::Note::ClearTemp, &e))?;
            open
        }
        None => create(job, &stream)?,
    };
    // 只有分段會跳著寫。磁碟不支援就照舊。
    if stream.validator.is_some() && !job.volume.sequential {
        let _ = disk::set_sparse(&open.temp, true);
    }
    job.record.total = stream.total;
    job.record.single = stream.validator.is_none();
    if let Some(total) = stream.total {
        job.check_space(total)?;
    }
    save_first(job, &open, &stream)?;
    Ok((open, stream))
}

/// 拿到的是網頁，但要的不是網頁（網址與伺服器給的檔名都不像，也不是正常的轉址）。
fn unwanted_page(job: &Job, response: &Response, to: &Url) -> bool {
    if job.record.web_ok || !is_page(response) {
        return false;
    }
    let given = response
        .header("content-disposition")
        .and_then(name::from_disposition);
    let named = [Some(job.url.last_segment()), given]
        .into_iter()
        .flatten()
        .any(|file| page_stem(&file).is_some());
    !named && !moved_to_its_page(&job.url, to)
}

/// 這個下載要的本來就是網頁。
fn downloads_a_page(job: &Job) -> bool {
    let saved = job.record.files.as_ref().map(|f| f.name.clone());
    [Some(job.url.last_segment()), saved]
        .into_iter()
        .flatten()
        .any(|file| page_stem(&file).is_some())
}

/// 像網頁的檔名去掉副檔名；不像就是 `None`。
pub(super) fn page_stem(file: &str) -> Option<String> {
    let file = file.to_ascii_lowercase();
    [".html", ".htm", ".xhtml", ".shtml"]
        .iter()
        .find_map(|e| file.strip_suffix(e).map(str::to_string))
}

/// `/guide` 轉到 `/guide.html`、`/docs` 轉到 `/docs/index.html` 這種。
/// 轉到別的名稱（多半是登入頁）照樣要問。
fn moved_to_its_page(from: &Url, to: &Url) -> bool {
    let Some(stem) = page_stem(&to.last_segment()) else {
        return false;
    };
    let path = from.path.split('?').next().unwrap_or("");
    let asked = from.last_segment().to_ascii_lowercase();
    let folder = path.trim_end_matches('/');
    let folder = percent_decode(folder.rsplit('/').next().unwrap_or("")).to_ascii_lowercase();
    let index = matches!(stem.as_str(), "index" | "default");
    let parent = to.path.split('?').next().unwrap_or("").rsplit('/').nth(1);
    let parent = percent_decode(parent.unwrap_or("")).to_ascii_lowercase();
    stem == asked || (index && parent == folder)
}

fn describe(response: Response, url: Url, answer: Answer) -> Stream {
    let whole = Whole::of(&response);
    let (total, validator) = match answer {
        // 只有 206 而且驗證資訊夠強，才分段與續傳。
        Answer::Partial(range) => (
            Some(range.total),
            headers::validator(
                response.header("etag"),
                response.header("last-modified"),
                response.header("date"),
            ),
        ),
        _ => (whole.total, None),
    };
    Stream {
        clean_end: whole.clean_end || total.is_some(),
        response,
        url,
        total,
        validator,
        done: Vec::new(),
        unpacked: false,
    }
}

/// 要了原始內容卻回壓縮過的：存下來會是一個打不開、看起來卻完整的檔。
fn reject_compressed(stream: &Stream) -> Result<(), Stop> {
    let encoding = stream
        .response
        .header("content-encoding")
        .map(str::to_ascii_lowercase);
    let plain = encoding.as_deref().is_none_or(|e| e == "identity");
    if plain || (packed(&stream.url) && encoding.as_deref() == Some("gzip")) {
        return Ok(());
    }
    Err(Stop::Failed(fm_core::download::Note::Compressed.code()))
}

fn create(job: &mut Job, stream: &Stream) -> Result<Open, Stop> {
    let forced = job.record.ai.as_ref().and_then(|ai| ai.forced_name());
    let wanted = forced.map_or_else(|| wanted_name(stream), str::to_owned);
    if let Some(total) = stream.total {
        job.check_space(total)?;
    }
    job.create(&wanted)
}

fn wanted_name(stream: &Stream) -> String {
    name::choose(
        stream.response.header("content-disposition"),
        &stream.url.last_segment(),
        stream.response.header("content-type"),
    )
}

/// 開始寫資料前先把驗證資訊記下來。
fn save_first(job: &Job, open: &Open, stream: &Stream) -> Result<(), Stop> {
    let first = Progress {
        seq: open.saved.seq + 1,
        temp: job.record.files.as_ref().map(|f| f.temp_id),
        total: stream.total,
        validator: stream.validator.clone(),
        done: Vec::new(),
    };
    // 舊的兩份都要蓋掉，不然清空的暫存檔會配到舊進度。
    progress::save(job.env.disk.as_ref(), &open.progress, &first)
        .and_then(|()| {
            let second = Progress {
                seq: first.seq + 1,
                ..first.clone()
            };
            progress::save(job.env.disk.as_ref(), &open.progress, &second)
        })
        .map_err(|e| failed(fm_core::download::Note::WriteProgress, &e))
}

/// 送第一個要求；斷線、5xx、429 照規定重試。
fn ask(
    job: &mut Job,
    from: Option<u64>,
    if_range: Option<String>,
) -> Result<(Response, Url, Answer), Stop> {
    let mut tries = 0;
    // 之前連得上過（有暫存檔）的下載，連不上時多等幾輪。
    let reached = job.record.files.is_some();
    loop {
        let target = Target {
            url: job.url.clone(),
            range: from.map(|f| format!("bytes={f}-")),
            if_range: if_range.clone(),
        };
        let transport = job.env.transport.clone();
        let result = job.blocking(move || {
            let headers = target.headers();
            fetch(transport.as_ref(), &target.url, &headers)
        })?;
        let mut offline = false;
        let (message, delay) = match result {
            Ok((response, url)) => match classify(&response) {
                Ok(answer) => return Ok((response, url, answer)),
                Err(problem) if problem.fatal => return Err(Stop::Failed(problem.message)),
                Err(problem) => (problem.message, problem.wait),
            },
            Err(e) if e.fatal => return Err(Stop::Failed(e.message)),
            Err(e) => {
                offline = e.offline && reached;
                (e.message, None)
            }
        };
        tries += 1;
        if tries > if offline { OFFLINE_TRIES } else { TRIES } {
            return Err(Stop::Failed(message));
        }
        let backoff = job.env.tuning.backoff(tries);
        if offline {
            wait_for_network(job, backoff, tries)?;
        } else {
            pause_before_retry(job, delay, backoff)?;
        }
    }
}

fn wait_for_network(job: &mut Job, time: Duration, attempt: u32) -> Result<(), Stop> {
    let seconds = time.as_secs_f64().ceil() as u64;
    job.set_state(fm_core::download::ItemState::Waiting {
        seconds,
        offline: true,
        attempt,
    });
    job.wait(time)?;
    job.set_state(fm_core::download::ItemState::Running);
    Ok(())
}

fn pause_before_retry(job: &mut Job, asked: Option<u64>, backoff: Duration) -> Result<(), Stop> {
    let Some(seconds) = asked else {
        return job.wait(backoff);
    };
    if seconds > LONGEST_WAIT {
        return Err(Stop::Failed(
            fm_core::download::Note::RetryLater { seconds }.code(),
        ));
    }
    job.set_state(fm_core::download::ItemState::Waiting {
        seconds,
        offline: false,
        attempt: 0,
    });
    job.wait(Duration::from_secs(seconds).max(backoff))?;
    job.set_state(fm_core::download::ItemState::Running);
    Ok(())
}
