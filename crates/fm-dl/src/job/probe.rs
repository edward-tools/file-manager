//! 第一個要求：決定能不能分段、多大、是不是同一個檔，需要時建立暫存檔。

use std::time::Duration;

use super::transfer::Stream;
use super::worker::{Answer, Target, Whole, classify};
use super::{Job, Open, Stop, failed, too_big};
use crate::headers::{self, Validator};
use crate::name;
use crate::net::{Response, fetch};
use crate::plan::{self, Range};
use crate::progress::{self, Progress};
use crate::url::Url;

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
    job.check_space(resume.total - job.record.done)?;
    let validator = resume.validator.clone();
    let (response, url, answer) = ask(job, Some(from), Some(validator.text().to_string()))?;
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
                return Err(Stop::Failed("伺服器回的區間不對。".into()));
            }
            let stream = Stream {
                response,
                url,
                total: Some(resume.total),
                validator: Some(validator),
                done: resume.done,
                clean_end: true,
            };
            Ok((open, Some(stream)))
        }
        Answer::Full => Err(refused(&validator, &response, resume.total)),
        Answer::Unsatisfiable => Err(Stop::Changed),
    }
}

/// 續傳卻拿到整份：同一個檔就是伺服器這次不肯分段，否則是換檔了。
fn refused(validator: &Validator, response: &Response, total: u64) -> Stop {
    let same = headers::same_version(
        validator,
        response.header("etag"),
        response.header("last-modified"),
    );
    if same && response.header("content-length").and_then(headers::number) == Some(total) {
        Stop::Failed("伺服器這次不接受續傳。稍後按「繼續」，或「重新下載」。".into())
    } else {
        Stop::Changed
    }
}

/// 從頭開始（也用在沒辦法續傳的舊下載：清掉自己的暫存檔）。
fn fresh(job: &mut Job, existing: Option<Open>) -> Result<(Open, Stream), Stop> {
    job.record.done = 0;
    let (mut response, mut url, mut answer) = ask(job, Some(0), None)?;
    let whole = matches!(answer, Answer::Partial(r) if r.start == 0 && r.end + 1 == r.total);
    if !whole && !matches!(answer, Answer::Full) {
        // 空檔案回 416；只回前面一截的伺服器也改用不分段的要求。
        (response, url, answer) = ask(job, None, None)?;
        if !matches!(answer, Answer::Full) {
            return Err(Stop::Failed("伺服器回的區間不對。".into()));
        }
    }
    let stream = describe(response, url, answer);
    reject_compressed(&stream)?;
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
                .map_err(|e| failed("清不掉舊的暫存檔", &e))?;
            open
        }
        None => create(job, &stream)?,
    };
    job.record.total = stream.total;
    job.record.single = stream.validator.is_none();
    if let Some(total) = stream.total {
        job.check_space(total)?;
    }
    save_first(job, &open, &stream)?;
    Ok((open, stream))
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
    }
}

/// 要了原始內容卻回壓縮過的：存下來會是一個打不開、看起來卻完整的檔。
fn reject_compressed(stream: &Stream) -> Result<(), Stop> {
    let encoding = stream
        .response
        .header("content-encoding")
        .map(str::to_ascii_lowercase);
    let plain = encoding.as_deref().is_none_or(|e| e == "identity");
    let file = stream.url.last_segment().to_ascii_lowercase();
    let packed = [".gz", ".tgz"].iter().any(|e| file.ends_with(e));
    if plain || (packed && encoding.as_deref() == Some("gzip")) {
        return Ok(());
    }
    Err(Stop::Failed("伺服器回傳壓縮過的內容，沒有下載。".into()))
}

fn create(job: &mut Job, stream: &Stream) -> Result<Open, Stop> {
    let wanted = name::choose(
        stream.response.header("content-disposition"),
        &stream.url.last_segment(),
    );
    if let Some(total) = stream.total {
        job.check_space(total)?;
    }
    job.create(&wanted)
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
        .map_err(|e| failed("寫不了進度檔", &e))
}

/// 送第一個要求；斷線、5xx、429 照規定重試。
fn ask(
    job: &mut Job,
    from: Option<u64>,
    if_range: Option<String>,
) -> Result<(Response, Url, Answer), Stop> {
    let mut tries = 0;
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
        let base = job.env.tuning.retry_base;
        let (message, delay) = match result {
            Ok((response, url)) => match classify(&response) {
                Ok(answer) => return Ok((response, url, answer)),
                Err(problem) if problem.fatal => return Err(Stop::Failed(problem.message)),
                Err(problem) => (problem.message, problem.wait),
            },
            Err(e) if e.fatal => return Err(Stop::Failed(e.message)),
            Err(e) => (e.message, None),
        };
        tries += 1;
        if tries > TRIES {
            return Err(Stop::Failed(message));
        }
        pause_before_retry(job, delay, base * (1 << (tries - 1)))?;
    }
}

fn pause_before_retry(job: &mut Job, asked: Option<u64>, backoff: Duration) -> Result<(), Stop> {
    let Some(seconds) = asked else {
        return job.wait(backoff);
    };
    if seconds > LONGEST_WAIT {
        return Err(Stop::Failed(format!(
            "伺服器要求 {seconds} 秒後再試，請晚點按「繼續」。"
        )));
    }
    job.set_state(fm_core::download::ItemState::Waiting { seconds });
    job.wait(Duration::from_secs(seconds).max(backoff))?;
    job.set_state(fm_core::download::ItemState::Running);
    Ok(())
}
