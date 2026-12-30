//! 一條連線做一段的一次嘗試，以及回應的判讀。

use std::io::{self, Read};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use std::fs::File;
use std::path::PathBuf;

use flate2::read::MultiGzDecoder;

use super::{Env, RUN, too_big};
use crate::disk;
use crate::headers::{self, ContentRange, Validator};
use crate::name;
use crate::net::{NetError, Response, fetch};
use crate::plan::Plan;
use crate::url::Url;

const CHUNK: usize = 64 * 1024;
/// 網頁解開後最多這麼大；正常的網頁不會超過。
const MOST_PAGE: u64 = 200 << 20;
const NO_ROOM: fm_core::download::Note = fm_core::download::Note::NoRoomForPage;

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
    /// 網路不通（連不上、逾時、中斷）。
    Offline {
        message: String,
        progressed: bool,
    },
    /// 429／503，幾秒後再試。
    Throttled(u64),
    /// 分段下載的某一條被 403 擋下，或沒回應就被關掉：可能是限制連線數。
    Refused {
        message: String,
        dropped: bool,
    },
    Changed,
    /// 重試時拿到網頁，原本要的不是。
    WebPage,
    Disk(io::Error),
    /// 解壓網頁停下來了，寫出來的部分不留。
    Discard(String),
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
        206 => partial(response)
            .ok_or_else(|| problem(fm_core::download::Note::BadRange.code(), false)),
        416 => Ok(Answer::Unsatisfiable),
        429 | 503 => {
            let asked = response
                .header("retry-after")
                .and_then(|v| headers::retry_after(v, response.header("date")));
            Err(Problem {
                message: fm_core::download::Note::ServerBusy { status }.code(),
                fatal: false,
                wait: Some(asked.unwrap_or(1)),
            })
        }
        408 | 500..=599 => Err(problem(
            fm_core::download::Note::ServerError { status }.code(),
            false,
        )),
        _ => Err(problem(
            fm_core::download::Note::ServerRefused { status }.code(),
            true,
        )),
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

pub(super) fn is_page(response: &Response) -> bool {
    let kind = name::media_type(response.header("content-type"));
    matches!(kind.as_str(), "text/html" | "application/xhtml+xml")
}

/// 網址本身就是壓縮檔：gzip 的內容要原樣存。
pub(super) fn packed(url: &Url) -> bool {
    let file = url.last_segment().to_ascii_lowercase();
    [".gz", ".tgz"].iter().any(|e| file.ends_with(e))
}

/// 要存的網頁被伺服器壓縮過：邊收邊解開，存下來才打得開。回傳有沒有解。
pub(super) fn unpack(response: &mut Response, url: &Url) -> bool {
    let gzip = response
        .header("content-encoding")
        .is_some_and(|v| v.eq_ignore_ascii_case("gzip"));
    if !gzip || !is_page(response) || packed(url) {
        return false;
    }
    let body = std::mem::replace(&mut response.body, Box::new(io::empty()));
    response.body = Box::new(Gzip {
        body: Some(body),
        decoder: None,
    });
    response.status = 200;
    response.headers.retain(|(name, _)| {
        !matches!(
            name.as_str(),
            "content-encoding" | "content-length" | "content-range" | "transfer-encoding"
        )
    });
    // gzip 自己有結尾，截斷了會報錯：跟分塊一樣能確認完整。
    let chunked = ("transfer-encoding".into(), "chunked".into());
    response.headers.push(chunked);
    true
}

type Body = Box<dyn Read + Send>;

/// 第一次讀才建解壓器：它一建立就讀 gzip 標頭，
/// 那要在下載執行緒裡等，暫停、取消、關窗才立刻有效。
struct Gzip {
    body: Option<Body>,
    decoder: Option<MultiGzDecoder<Body>>,
}

impl Read for Gzip {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let body = &mut self.body;
        let decoder = self.decoder.get_or_insert_with(|| {
            MultiGzDecoder::new(body.take().unwrap_or_else(|| Box::new(io::empty())))
        });
        decoder.read(buffer).map_err(|e| {
            // 網路的錯誤照原樣（要分得出斷線）；其他是內容沒收完或壞了。
            if e.get_ref().is_some_and(|inner| inner.is::<NetError>()) {
                e
            } else {
                io::Error::new(e.kind(), fm_core::download::Note::BadGzip.code())
            }
        })
    }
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
    /// 第一個回應就是網頁：要的本來就是，或使用者答應照樣存。
    pub want_page: bool,
    /// 正在邊收邊解壓網頁：大小事先不知道。
    pub unpacked: bool,
    /// 暫存檔所在的資料夾（查剩餘空間）。
    pub folder: PathBuf,
    /// 現在有幾條連線正在收內容。
    pub receiving: AtomicUsize,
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
    context.receiving.fetch_add(1, Ordering::SeqCst);
    let outcome = pump(context, index, response);
    context.receiving.fetch_sub(1, Ordering::SeqCst);
    outcome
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
            if e.dropped && ranged {
                Outcome::Refused {
                    message: e.message,
                    dropped: true,
                }
            } else {
                broken(e, false)
            }
        })
    };
    let (mut response, mut url) = send(&target)?;
    let expired = matches!(response.status, 400..=499) && response.status != 429;
    if expired && context.url != context.original {
        target.url = context.original.clone();
        (response, url) = send(&target)?;
    }
    // 錯誤頁不解壓：先看狀態碼。
    if context.want_page && response.status == 200 {
        unpack(&mut response, &url);
    }
    check(context, &response, from, to)?;
    if context.validator.is_none() {
        // 不能續傳：確定拿到的是同一個檔，才清掉上次收到的部分從頭寫。
        let mut sink = context.shared.lock();
        sink.plan.rewind(index, 0);
        if let Some(file) = &sink.file {
            file.set_len(0).map_err(Outcome::Disk)?;
        }
    }
    Ok(response)
}

fn broken(error: NetError, progressed: bool) -> Outcome {
    if error.fatal {
        Outcome::Fatal(error.message)
    } else if error.offline {
        Outcome::Offline {
            message: error.message,
            progressed,
        }
    } else {
        retry(error.message, progressed)
    }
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
        (true, _) if response.status == 403 && context.validator.is_some() => Outcome::Refused {
            message: p.message,
            dropped: false,
        },
        (true, _) => Outcome::Fatal(p.message),
        (false, Some(seconds)) => Outcome::Throttled(seconds),
        (false, None) => retry(p.message, false),
    })?;
    let body = matches!(answer, Answer::Full | Answer::Partial(_));
    if body && !context.want_page && is_page(response) {
        return Err(Outcome::WebPage);
    }
    let Some(expected) = &context.validator else {
        return match answer {
            Answer::Full if Whole::of(response) == context.first => Ok(()),
            Answer::Full => Err(Outcome::Changed),
            _ => Err(retry(fm_core::download::Note::BadRange.code(), false)),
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
        Answer::Full => Err(retry(fm_core::download::Note::WholeForPart.code(), false)),
        Answer::Partial(r) if Some(r.total) != context.total => Err(Outcome::Changed),
        Answer::Partial(r) if r.start != from || r.end + 1 != to => {
            Err(retry(fm_core::download::Note::BadRange.code(), false))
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
            Err(e) => {
                return match e.downcast::<NetError>() {
                    Ok(error) => broken(error, progressed(got)),
                    Err(e) => retry(e.to_string(), progressed(got)),
                };
            }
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
        retry(fm_core::download::Note::ShortData.code(), progressed)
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
    if context.unpacked {
        if at + count as u64 > MOST_PAGE {
            let message = fm_core::download::Note::PageTooBig.code();
            return Err(Outcome::Discard(message));
        }
        let free = context.env.disk.free_space(&context.folder);
        if free.map_err(Outcome::Disk)? < count as u64 + (1 << 20) {
            return Err(Outcome::Discard(NO_ROOM.code()));
        }
    }
    if let Err(error) = context.env.disk.write_at(file, at, &data[..count]) {
        plan.rewind(index, at);
        let full = error
            .raw_os_error()
            .is_some_and(|c| disk::DISK_FULL.contains(&c));
        return Err(if context.unpacked && full {
            Outcome::Discard(NO_ROOM.code())
        } else {
            Outcome::Disk(error)
        });
    }
    Ok(plan.finished(index))
}
