//! 一條連線做一段的一次嘗試，以及回應的判讀。

use std::io::{self, Read};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};

use std::fs::File;

use super::{Env, RUN, too_big};
use crate::headers::{self, ContentRange, Validator};
use crate::net::{Response, fetch};
use crate::plan::Plan;
use crate::url::Url;

const CHUNK: usize = 64 * 1024;

/// 寫檔的唯一入口。`file` 拿走之後（暫停、完成），放棄的連線就寫不進去了。
pub(super) struct Sink {
    pub file: Option<File>,
    pub plan: Plan,
}

pub(super) struct Shared {
    sink: Mutex<Sink>,
}

impl Shared {
    pub fn new(file: File, plan: Plan) -> Shared {
        Shared {
            sink: Mutex::new(Sink {
                file: Some(file),
                plan,
            }),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, Sink> {
        self.sink.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Debug)]
pub(super) enum Outcome {
    /// 這段做完了（大小不明時是串流正常結束）。
    Finished,
    Failed {
        message: String,
        progressed: bool,
    },
    Fatal(String),
    /// 429／503，幾秒後再試。
    Throttled(u64),
    Changed,
    Disk(io::Error),
    Stopped,
}

/// 一次要求要帶的東西。
pub(super) struct Target {
    pub url: Url,
    pub range: Option<String>,
    pub if_range: Option<String>,
}

impl Target {
    pub fn headers(&self) -> Vec<(&'static str, String)> {
        let range = self.range.clone().map(|r| ("Range", r));
        let guard = self.if_range.clone().map(|v| ("If-Range", v));
        range.into_iter().chain(guard).collect()
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Answer {
    Partial(ContentRange),
    Full,
    Unsatisfiable,
}

pub(super) struct Problem {
    pub message: String,
    pub fatal: bool,
    /// 伺服器要求等幾秒（429／503）。
    pub wait: Option<u64>,
}

fn problem(message: String, fatal: bool) -> Problem {
    Problem {
        message,
        fatal,
        wait: None,
    }
}

pub(super) fn classify(response: &Response) -> Result<Answer, Problem> {
    let status = response.status;
    match status {
        200 => Ok(Answer::Full),
        206 => partial(response).ok_or_else(|| problem("伺服器回的區間不對。".into(), false)),
        416 => Ok(Answer::Unsatisfiable),
        429 | 503 => {
            let asked = response
                .header("retry-after")
                .and_then(|v| headers::retry_after(v, response.header("date")));
            Err(Problem {
                message: format!("伺服器忙碌中（{status}）。"),
                fatal: false,
                wait: Some(asked.unwrap_or(1)),
            })
        }
        408 | 500..=599 => Err(problem(format!("伺服器錯誤（{status}）。"), false)),
        _ => Err(problem(format!("伺服器拒絕（{status}）。"), true)),
    }
}

/// 206 要有合理的 `Content-Range`；有 `Content-Length` 就要跟區間一樣長。
fn partial(response: &Response) -> Option<Answer> {
    let range = headers::content_range(response.header("content-range")?)?;
    let length = response.header("content-length").and_then(headers::number);
    length
        .is_none_or(|n| n == range.end - range.start + 1)
        .then_some(Answer::Partial(range))
}

/// 整份回應的樣子。不能續傳的下載每次重抓都要跟第一次一樣，
/// 不然沿用舊的長度會把截短的檔當成完成。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Whole {
    pub total: Option<u64>,
    /// 串流結束能不能確認是完整的（有大小或分塊結尾）。
    pub clean_end: bool,
    etag: Option<String>,
    modified: Option<String>,
    encoding: Option<String>,
}

impl Whole {
    /// 200 回應自己說的長度。
    pub fn of(response: &Response) -> Whole {
        let chunked = response
            .header("transfer-encoding")
            .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
        let total = (!chunked)
            .then(|| response.header("content-length").and_then(headers::number))
            .flatten();
        Whole::with(response, total, chunked || total.is_some())
    }

    /// 長度另外決定（第一個回應是 206 時用整份的長度）。
    pub fn with(response: &Response, total: Option<u64>, clean_end: bool) -> Whole {
        let text = |name| response.header(name).map(str::to_string);
        Whole {
            total,
            clean_end,
            etag: text("etag"),
            modified: text("last-modified"),
            encoding: text("content-encoding"),
        }
    }
}

/// 所有連線共用的資訊。
pub(super) struct Context {
    pub env: Arc<Env>,
    pub shared: Arc<Shared>,
    pub control: Arc<std::sync::atomic::AtomicU8>,
    /// 轉址後的網址；過期時退回原網址。
    pub url: Url,
    pub original: Url,
    pub total: Option<u64>,
    /// 目的磁碟的單一檔案上限。大小不明的下載寫到這裡才知道。
    pub max_file: Option<u64>,
    pub validator: Option<Validator>,
    /// 第一個回應的樣子。
    pub first: Whole,
}

impl Context {
    fn stopped(&self) -> bool {
        self.control.load(Ordering::SeqCst) != RUN
    }
}

/// `ready` 是第一個要求已經拿到的回應。
pub(super) fn run(context: &Context, index: usize, ready: Option<Response>) -> Outcome {
    let response = match ready {
        Some(response) => response,
        None => match request(context, index) {
            Ok(response) => response,
            Err(outcome) => return outcome,
        },
    };
    pump(context, index, response)
}

fn request(context: &Context, index: usize) -> Result<Response, Outcome> {
    let (from, to) = context.shared.lock().plan.wanted(index);
    let ranged = context.validator.is_some();
    let mut target = Target {
        url: context.url.clone(),
        range: ranged.then(|| format!("bytes={from}-{}", to - 1)),
        if_range: context.validator.as_ref().map(|v| v.text().to_string()),
    };
    let send = |t: &Target| {
        fetch(context.env.transport.as_ref(), &t.url, &t.headers()).map_err(|e| {
            if e.fatal {
                Outcome::Fatal(e.message)
            } else {
                retry(e.message, false)
            }
        })
    };
    let (mut response, _) = send(&target)?;
    let expired = matches!(response.status, 400..=499) && response.status != 429;
    if expired && context.url != context.original {
        target.url = context.original.clone();
        response = send(&target)?.0;
    }
    check(context, &response, from, to)?;
    Ok(response)
}

fn retry(message: String, progressed: bool) -> Outcome {
    Outcome::Failed {
        message,
        progressed,
    }
}

/// 回應一定要是「同一個檔的這一段」，否則一個位元組都不寫。
fn check(context: &Context, response: &Response, from: u64, to: u64) -> Result<(), Outcome> {
    let answer = classify(response).map_err(|p| match (p.fatal, p.wait) {
        (true, _) => Outcome::Fatal(p.message),
        (false, Some(seconds)) => Outcome::Throttled(seconds),
        (false, None) => retry(p.message, false),
    })?;
    let Some(expected) = &context.validator else {
        return match answer {
            Answer::Full if Whole::of(response) == context.first => Ok(()),
            Answer::Full => Err(Outcome::Changed),
            _ => Err(retry("伺服器回的區間不對。".into(), false)),
        };
    };
    let same = headers::same_version(
        expected,
        response.header("etag"),
        response.header("last-modified"),
    );
    match answer {
        _ if !same => Err(Outcome::Changed),
        Answer::Unsatisfiable => Err(Outcome::Changed),
        Answer::Full => Err(retry("伺服器對分段回了整份。".into(), false)),
        Answer::Partial(r) if Some(r.total) != context.total => Err(Outcome::Changed),
        Answer::Partial(r) if r.start != from || r.end + 1 != to => {
            Err(retry("伺服器回的區間不對。".into(), false))
        }
        Answer::Partial(_) => Ok(()),
    }
}

/// 邊收邊寫，直到這段滿了或連線結束。
fn pump(context: &Context, index: usize, response: Response) -> Outcome {
    let mut body = response.body;
    let mut buffer = vec![0u8; CHUNK];
    let mut got = 0u64;
    let progressed = |got: u64| got >= context.env.tuning.min_segment;
    loop {
        if context.stopped() {
            return Outcome::Stopped;
        }
        let read = match body.read(&mut buffer) {
            Ok(read) => read,
            Err(e) => return retry(e.to_string(), progressed(got)),
        };
        if read == 0 {
            return ended(context, index, progressed(got));
        }
        context.env.limiter.consume(read, &|| context.stopped());
        match write(context, index, &buffer[..read]) {
            Ok(false) => got += read as u64,
            Ok(true) => return Outcome::Finished,
            Err(outcome) => return outcome,
        }
    }
}

/// 連線結束：大小不明的串流算完成，其他要剛好收滿。
fn ended(context: &Context, index: usize, progressed: bool) -> Outcome {
    if context.total.is_none() || context.shared.lock().plan.finished(index) {
        Outcome::Finished
    } else {
        retry("收到的資料比伺服器說的少。".into(), progressed)
    }
}

/// 回傳這段是不是寫滿了。
fn write(context: &Context, index: usize, data: &[u8]) -> Result<bool, Outcome> {
    let mut sink = context.shared.lock();
    let Sink { file, plan } = &mut *sink;
    let Some(file) = file else {
        return Err(Outcome::Stopped);
    };
    let (at, count) = plan.advance(index, data.len());
    if context.max_file.is_some_and(|max| at + count as u64 > max) {
        plan.rewind(index, at);
        return Err(Outcome::Fatal(too_big(None)));
    }
    if let Err(error) = context.env.disk.write_at(file, at, &data[..count]) {
        plan.rewind(index, at);
        return Err(Outcome::Disk(error));
    }
    Ok(plan.finished(index))
}
