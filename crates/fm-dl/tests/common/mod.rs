//! 只綁 127.0.0.1 的測試伺服器與引擎的測試外殼。
#![allow(dead_code)]

use std::collections::VecDeque;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::download::{Command, Connections, Event, Item, ItemState, NewDownload};
use fm_dl::disk::{Disk, RealDisk};
use fm_dl::engine::{Engine, Message};
use fm_dl::job::{Env, Tuning};
use fm_dl::net::Transport;
use fm_dl::system::{Quiet, System};
use fm_dl::winhttp::{Shared, WinHttp};

pub const DATE: &str = "Sat, 26 Dec 2026 12:00:00 GMT";
pub const OLD: &str = "Mon, 01 Jan 2024 00:00:00 GMT";

/// 下一個要求要怎麼搞破壞。
#[derive(Clone, Debug)]
pub enum Fault {
    /// 回這個狀態碼，可帶 `Retry-After`。
    Status(u16, Option<String>),
    /// 有 `Range` 也回 200 整份。
    Whole,
    /// `Content-Range` 寫錯。
    WrongRange,
    /// 送這麼多位元組就斷線。
    Cut(usize),
    /// 標頭與內容照舊，只把狀態碼換掉（有內容的錯誤頁）。
    Code(u16),
    /// 送完標頭就沒下文。
    Stall,
    /// 收到要求後不回應就關掉。
    Drop,
    /// 照常回。
    None,
}

#[derive(Clone)]
pub struct Site {
    pub data: Arc<Vec<u8>>,
    pub etag: Option<String>,
    pub modified: Option<String>,
    pub ranges: bool,
    pub honor_if_range: bool,
    /// 每條連線每秒位元組。
    pub rate: Option<u64>,
    pub send_length: bool,
    pub chunked: bool,
    /// 分塊傳到一半就斷。
    pub truncate_chunks: bool,
    pub disposition: Option<String>,
    pub extra: Vec<String>,
    /// 原樣寫進回應的標頭行（放非 UTF-8 的位元組）。
    pub raw: Vec<Vec<u8>>,
    pub redirect: Option<String>,
    /// `/start` 轉到哪裡，原始位元組。
    pub location: Option<Vec<u8>>,
    /// 收到要求後不回應。
    pub silent: bool,
    /// 回完下一個要求之後換成這一版（網站中途換檔）。
    pub next: Option<Box<Site>>,
}

impl Site {
    pub fn new(data: Vec<u8>) -> Site {
        Site {
            data: Arc::new(data),
            etag: Some("\"v1\"".into()),
            modified: Some(OLD.into()),
            ranges: true,
            honor_if_range: true,
            rate: None,
            send_length: true,
            chunked: false,
            truncate_chunks: false,
            disposition: None,
            extra: Vec::new(),
            raw: Vec::new(),
            redirect: None,
            location: None,
            silent: false,
            next: None,
        }
    }
}

pub struct Server {
    pub port: u16,
    pub site: Arc<Mutex<Site>>,
    pub faults: Arc<Mutex<VecDeque<Fault>>>,
    /// 收到的要求（請求行與標頭）。
    pub requests: Arc<Mutex<Vec<String>>>,
    pub sent: Arc<AtomicU64>,
}

impl Server {
    pub fn start(site: Site) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Server {
            port: listener.local_addr().unwrap().port(),
            site: Arc::new(Mutex::new(site)),
            faults: Arc::default(),
            requests: Arc::default(),
            sent: Arc::default(),
        };
        let (site, faults) = (server.site.clone(), server.faults.clone());
        let (requests, sent) = (server.requests.clone(), server.sent.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (site, faults) = (site.clone(), faults.clone());
                let (requests, sent) = (requests.clone(), sent.clone());
                thread::spawn(move || {
                    let _ = serve(stream, &site, &faults, &requests, &sent);
                });
            }
        });
        server
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}/{path}", self.port)
    }

    pub fn edit(&self, change: impl FnOnce(&mut Site)) {
        change(&mut self.site.lock().unwrap());
    }

    pub fn fault(&self, faults: impl IntoIterator<Item = Fault>) {
        self.faults.lock().unwrap().extend(faults);
    }

    pub fn count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

fn header<'a>(request: &'a str, name: &str) -> Option<&'a str> {
    request.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

fn read_request(stream: &TcpStream) -> io::Result<String> {
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            return Ok(request);
        }
        request.push_str(&line);
    }
}

/// 回傳要送的區間（含頭不含尾）。
fn asked_range(request: &str, site: &Site) -> Option<(usize, usize)> {
    if !site.ranges {
        return None;
    }
    let guard = header(request, "If-Range");
    let current = [site.etag.as_deref(), site.modified.as_deref()];
    if site.honor_if_range && guard.is_some_and(|g| !current.contains(&Some(g))) {
        return None;
    }
    let (from, to) = header(request, "Range")?
        .strip_prefix("bytes=")?
        .split_once('-')?;
    let from: usize = from.parse().ok()?;
    let to = to.parse::<usize>().map_or(site.data.len(), |t| t + 1);
    Some((from, to.min(site.data.len())))
}

fn serve(
    mut stream: TcpStream,
    site: &Mutex<Site>,
    faults: &Mutex<VecDeque<Fault>>,
    requests: &Mutex<Vec<String>>,
    sent: &AtomicU64,
) -> io::Result<()> {
    let request = read_request(&stream)?;
    requests.lock().unwrap().push(request.clone());
    let site = {
        let mut shared = site.lock().unwrap();
        let current = shared.clone();
        if let Some(next) = shared.next.take() {
            *shared = *next;
        }
        current
    };
    if site.silent {
        thread::sleep(Duration::from_secs(60));
        return Ok(());
    }
    let target = site.redirect.clone().map(String::into_bytes);
    if let Some(target) = target.or_else(|| site.location.clone())
        && request.starts_with("GET /start")
    {
        let head = [
            b"HTTP/1.1 302 Found\r\nLocation: ".as_slice(),
            &target,
            b"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ]
        .concat();
        return stream.write_all(&head);
    }
    let fault = faults.lock().unwrap().pop_front().unwrap_or(Fault::None);
    respond(&mut stream, &request, &site, &fault, sent)
}

fn respond(
    stream: &mut TcpStream,
    request: &str,
    site: &Site,
    fault: &Fault,
    sent: &AtomicU64,
) -> io::Result<()> {
    if matches!(fault, Fault::Drop) {
        return Ok(());
    }
    let mut head = vec![format!("Date: {DATE}"), "Connection: close".into()];
    if let Fault::Status(code, retry) = fault {
        head.extend(retry.iter().map(|r| format!("Retry-After: {r}")));
        head.push("Content-Length: 0".into());
        return write_head(stream, *code, &head, &[]);
    }
    head.extend(site.etag.iter().map(|e| format!("ETag: {e}")));
    head.extend(site.modified.iter().map(|m| format!("Last-Modified: {m}")));
    head.extend(
        site.disposition
            .iter()
            .map(|d| format!("Content-Disposition: {d}")),
    );
    head.extend(site.extra.clone());
    let total = site.data.len();
    let range = match fault {
        Fault::Whole => None,
        _ => asked_range(request, site),
    };
    let (status, from, to) = match range {
        Some((from, _)) if from >= total => {
            head.push(format!("Content-Range: bytes */{total}"));
            head.push("Content-Length: 0".into());
            return write_head(stream, 416, &head, &[]);
        }
        Some((from, to)) => {
            let shown = if matches!(fault, Fault::WrongRange) {
                from + 1
            } else {
                from
            };
            head.push(format!("Content-Range: bytes {shown}-{}/{total}", to - 1));
            (206, from, to)
        }
        None => (200, 0, total),
    };
    if site.chunked {
        head.push("Transfer-Encoding: chunked".into());
    } else if site.send_length {
        head.push(format!("Content-Length: {}", to - from));
    }
    let status = match fault {
        Fault::Code(code) => *code,
        _ => status,
    };
    write_head(stream, status, &head, &site.raw)?;
    if matches!(fault, Fault::Stall) {
        thread::sleep(Duration::from_secs(60));
        return Ok(());
    }
    let limit = match fault {
        Fault::Cut(n) => *n,
        _ => usize::MAX,
    };
    send_body(stream, &site.data[from..to], site, limit, sent)
}

fn write_head(
    stream: &mut TcpStream,
    status: u16,
    head: &[String],
    raw: &[Vec<u8>],
) -> io::Result<()> {
    let mut text = format!("HTTP/1.1 {status} X\r\n{}\r\n", head.join("\r\n")).into_bytes();
    for line in raw {
        text.extend_from_slice(line);
        text.extend_from_slice(b"\r\n");
    }
    text.extend_from_slice(b"\r\n");
    stream.write_all(&text)
}

fn send_body(
    stream: &mut TcpStream,
    body: &[u8],
    site: &Site,
    limit: usize,
    sent: &AtomicU64,
) -> io::Result<()> {
    let cut = body.len().min(limit);
    let cut = if site.truncate_chunks { cut / 2 } else { cut };
    let started = Instant::now();
    let mut done = 0usize;
    for piece in body[..cut].chunks(32 * 1024) {
        if site.chunked {
            write!(stream, "{:x}\r\n", piece.len())?;
            stream.write_all(piece)?;
            stream.write_all(b"\r\n")?;
        } else {
            stream.write_all(piece)?;
        }
        done += piece.len();
        sent.fetch_add(piece.len() as u64, Ordering::Relaxed);
        if let Some(rate) = site.rate {
            let due = Duration::from_secs_f64(done as f64 / rate as f64);
            thread::sleep(due.saturating_sub(started.elapsed()));
        }
    }
    if site.chunked && cut == body.len() {
        stream.write_all(b"0\r\n\r\n")?;
    }
    Ok(())
}

/// 不可壓縮、每個位置都不同的測試資料。
pub fn payload(len: usize) -> Vec<u8> {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut data = Vec::with_capacity(len + 8);
    while data.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data.extend_from_slice(&state.to_le_bytes());
    }
    data.truncate(len);
    data
}

/// 系統暫存資料夾裡自己的子資料夾，用完刪掉。
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new() -> Folder {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("fm-dl-test-{}-{n}", std::process::id()));
        fs::create_dir_all(path.join("out")).unwrap();
        Folder(path)
    }

    pub fn out(&self) -> PathBuf {
        self.0.join("out")
    }

    pub fn state(&self) -> PathBuf {
        self.0.join("state")
    }

    /// 目的資料夾裡的檔名（排序過）。
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.out())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 模擬磁碟：寫超過 `room` 就回「磁碟已滿」。
pub struct SmallDisk {
    pub room: AtomicU64,
    pub free: u64,
}

impl Disk for SmallDisk {
    fn free_space(&self, _: &Path) -> io::Result<u64> {
        Ok(self.free)
    }

    fn write_at(&self, file: &fs::File, offset: u64, data: &[u8]) -> io::Result<()> {
        // 進度檔（固定 64 KB，事先佔好）照寫；只限制資料檔。
        if data.len() > 1024 && file.metadata()?.len() != 64 * 1024 {
            let left = self.room.load(Ordering::SeqCst);
            if left < data.len() as u64 {
                return Err(io::Error::from_raw_os_error(112));
            }
            self.room.store(left - data.len() as u64, Ordering::SeqCst);
        }
        RealDisk.write_at(file, offset, data)
    }
}

pub fn tuning() -> Tuning {
    Tuning {
        min_segment: 64 * 1024,
        retry_base: Duration::from_millis(20),
        measure: Duration::from_millis(200),
    }
}

pub struct Harness {
    sender: Sender<Message>,
    pub events: Receiver<Event>,
    thread: Option<thread::JoinHandle<()>>,
    /// 收過的事件。
    pub seen: Vec<Event>,
}

impl Harness {
    pub fn start(state: PathBuf) -> Harness {
        Harness::with(state, Arc::new(RealDisk), tuning())
    }

    pub fn with(state: PathBuf, disk: Arc<dyn Disk>, tuning: Tuning) -> Harness {
        let http = Arc::new(Shared(Arc::new(WinHttp::new().unwrap())));
        Harness::over(state, http, disk, tuning)
    }

    /// 換掉傳輸層（假代理、模擬斷網）。
    pub fn over(
        state: PathBuf,
        transport: Arc<dyn Transport>,
        disk: Arc<dyn Disk>,
        tuning: Tuning,
    ) -> Harness {
        Harness::on(state, transport, disk, tuning, Box::new(Quiet))
    }

    /// 換掉時鐘與電源要求。
    pub fn on(
        state: PathBuf,
        transport: Arc<dyn Transport>,
        disk: Arc<dyn Disk>,
        tuning: Tuning,
        system: Box<dyn System>,
    ) -> Harness {
        let (sender, messages) = mpsc::channel();
        let (out, events) = mpsc::channel();
        let inner = sender.clone();
        let thread = thread::spawn(move || {
            let env = Env {
                transport,
                disk,
                limiter: Arc::default(),
                tuning,
            };
            let output = Box::new(move |event| {
                let _ = out.send(event);
            });
            Engine::new(env, state, inner, output)
                .unwrap()
                .with_system(system)
                .run(&messages);
        });
        Harness {
            sender,
            events,
            thread: Some(thread),
            seen: Vec::new(),
        }
    }

    pub fn send(&self, command: Command) {
        self.sender.send(Message::Command(command)).unwrap();
    }

    pub fn close(&mut self) {
        let _ = self.sender.send(Message::Closed);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }

    pub fn until(&mut self, what: &str, test: impl Fn(&Item) -> bool) -> Item {
        // GitHub 上一條連線下載 128 MB 要 256 秒（tests/speed.rs）。
        let deadline = Instant::now() + Duration::from_secs(400);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = self
                .events
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("等不到 {what}：{:?}", self.seen.last()));
            self.seen.push(event.clone());
            if let Event::Item(item) = event
                && test(&item)
            {
                return item;
            }
        }
    }

    /// 等到停下來（完成、失敗、暫停、換檔）。
    pub fn settled(&mut self) -> Item {
        self.until("停下來", |i| {
            matches!(
                i.state,
                ItemState::Done
                    | ItemState::Failed { .. }
                    | ItemState::Changed
                    | ItemState::WebPage
                    | ItemState::Paused
            )
        })
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn new_download(id: &str, url: String, folder: &Folder, n: Connections) -> NewDownload {
    NewDownload {
        ai: None,
        id: id.into(),
        url,
        folder: folder.out(),
        connections: n,
        sha256: None,
        options: Default::default(),
    }
}
