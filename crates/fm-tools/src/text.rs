//! 文字編碼：判斷、解碼、換行、轉成別的編碼。
//!
//! 舊中文與日文編碼的判斷用壓縮檔名那一套常用字評分（小實驗 5：`chardetng` 在短內容會判錯）。

use std::io::Read;
use std::path::Path;

use encoding_rs::{
    BIG5, Decoder, DecoderResult, Encoder, EncoderResult, Encoding, GBK, SHIFT_JIS, UTF_8,
    UTF_16BE, UTF_16LE, WINDOWS_1252,
};
use fm_core::archive::NameEncoding;
use fm_core::tools::{BadChar, Newline, NewlineCounts, TextEncoding, TextPreview, ToolError};

use crate::util::{self, Meter, Output, Tick};

/// 用多少內容判斷編碼。
const SAMPLE: usize = 128 * 1024;
/// 預覽顯示的量。
const PREVIEW: usize = 16 * 1024;
/// 轉不過去的字列出幾個位置。
const PLACES: usize = 50;
const CHUNK: usize = 64 * 1024;

/// 判斷編碼。回傳 `None` 表示是二進位檔。
pub fn detect(sample: &[u8]) -> Option<TextEncoding> {
    if sample.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some(TextEncoding::Utf8Bom);
    }
    if sample.starts_with(&[0xFF, 0xFE]) {
        return Some(TextEncoding::Utf16Le);
    }
    if sample.starts_with(&[0xFE, 0xFF]) {
        return Some(TextEncoding::Utf16Be);
    }
    if sample.contains(&0) {
        // 沒有 BOM 的 UTF-16：英數與換行的高位元組是 0，固定落在同一邊。
        let zeros = |from: usize| {
            sample
                .iter()
                .skip(from)
                .step_by(2)
                .filter(|&&b| b == 0)
                .count()
        };
        let (even, odd) = (zeros(0), zeros(1));
        let half = sample.len() / 2;
        return if odd * 10 > half && even * 20 < odd {
            Some(TextEncoding::Utf16Le)
        } else if even * 10 > half && odd * 20 < even {
            Some(TextEncoding::Utf16Be)
        } else {
            None
        };
    }
    match std::str::from_utf8(sample) {
        Ok(_) => return Some(TextEncoding::Utf8),
        // 只是樣本切在字中間。
        Err(e) if e.error_len().is_none() => return Some(TextEncoding::Utf8),
        Err(_) => {}
    }
    // 切在換行，不讓半個字影響判斷。
    let cut = sample
        .iter()
        .rposition(|&b| b == b'\n')
        .filter(|&at| sample.len() >= SAMPLE && at > 0)
        .unwrap_or(sample.len());
    Some(
        match fm_archive::encoding::detect(sample[..cut].split(|&b| b == b'\n')) {
            NameEncoding::Big5 => TextEncoding::Big5,
            NameEncoding::Gbk => TextEncoding::Gbk,
            NameEncoding::ShiftJis => TextEncoding::ShiftJis,
            NameEncoding::Utf8 | NameEncoding::Auto => TextEncoding::Utf8,
            NameEncoding::Cp437 => TextEncoding::Western,
        },
    )
}

/// 從檔案裡第一段非英數的內容判斷（前面一大段英數看不出編碼）。
pub fn detect_file(path: &Path, meter: &mut Meter) -> Result<Option<TextEncoding>, ToolError> {
    let mut file = util::open(path).map_err(|e| util::failed(path, &e))?;
    let mut first = Vec::new();
    (&mut file)
        .take(SAMPLE as u64)
        .read_to_end(&mut first)
        .map_err(|e| util::failed(path, &e))?;
    let found = detect(&first);
    if found != Some(TextEncoding::Utf8) || first.iter().any(|&b| b >= 0x80) {
        return Ok(found);
    }
    let mut buffer = vec![0u8; SAMPLE];
    loop {
        meter.check()?;
        let n = file.read(&mut buffer).map_err(|e| util::failed(path, &e))?;
        if n == 0 {
            return Ok(found);
        }
        if let Some(at) = buffer[..n].iter().position(|&b| b >= 0x80 || b == 0) {
            let start = buffer[..at]
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(0, |p| p + 1);
            let mut sample = buffer[start..n].to_vec();
            (&mut file)
                .take((SAMPLE - sample.len().min(SAMPLE)) as u64)
                .read_to_end(&mut sample)
                .map_err(|e| util::failed(path, &e))?;
            return Ok(detect(&sample));
        }
    }
}

fn encoding_of(encoding: TextEncoding) -> &'static Encoding {
    match encoding {
        TextEncoding::Utf8 | TextEncoding::Utf8Bom => UTF_8,
        TextEncoding::Utf16Le => UTF_16LE,
        TextEncoding::Utf16Be => UTF_16BE,
        TextEncoding::Big5 => BIG5,
        TextEncoding::Gbk => GBK,
        TextEncoding::ShiftJis => SHIFT_JIS,
        TextEncoding::Western => WINDOWS_1252,
    }
}

fn bom_of(encoding: TextEncoding) -> &'static [u8] {
    match encoding {
        TextEncoding::Utf8Bom => &[0xEF, 0xBB, 0xBF],
        TextEncoding::Utf16Le => &[0xFF, 0xFE],
        TextEncoding::Utf16Be => &[0xFE, 0xFF],
        _ => &[],
    }
}

/// 分段解碼；讀不出來的地方換成 U+FFFD 並計數。
struct Reader {
    decoder: Decoder,
    unreadable: u64,
}

impl Reader {
    fn new(from: TextEncoding) -> Self {
        Reader {
            decoder: encoding_of(from).new_decoder_without_bom_handling(),
            unreadable: 0,
        }
    }

    fn push(&mut self, mut bytes: &[u8], last: bool, out: &mut String) {
        loop {
            out.reserve(bytes.len() * 3 + 16);
            let (result, read) = self
                .decoder
                .decode_to_string_without_replacement(bytes, out, last);
            bytes = &bytes[read..];
            match result {
                DecoderResult::InputEmpty => return,
                DecoderResult::OutputFull => {}
                DecoderResult::Malformed(..) => {
                    self.unreadable += 1;
                    out.push('\u{fffd}');
                }
            }
        }
    }
}

/// 把解出來的文字一段段交出去。開頭與 `from` 相符的 BOM 去掉。
fn decode_file(
    path: &Path,
    from: TextEncoding,
    meter: &mut Meter,
    mut each: impl FnMut(&str) -> Result<(), ToolError>,
) -> Result<u64, ToolError> {
    let mut file = util::open(path).map_err(|e| util::failed(path, &e))?;
    let mut reader = Reader::new(from);
    let mut buffer = vec![0u8; CHUNK];
    let mut text = String::new();
    let mut head = Vec::new();
    (&mut file)
        .take(3)
        .read_to_end(&mut head)
        .map_err(|e| util::failed(path, &e))?;
    let bom = match from {
        TextEncoding::Utf8 => bom_of(TextEncoding::Utf8Bom),
        other => bom_of(other),
    };
    let skip = if !bom.is_empty() && head.starts_with(bom) {
        bom.len()
    } else {
        0
    };
    reader.push(&head[skip..], false, &mut text);
    loop {
        let n = meter.read(&mut file, &mut buffer, path)?;
        reader.push(&buffer[..n], n == 0, &mut text);
        each(&text)?;
        text.clear();
        if n == 0 {
            return Ok(reader.unreadable);
        }
    }
}

/// 換行的統計與改寫；`\r\n` 可能切在兩段中間。
struct Lines {
    target: Newline,
    pending_cr: bool,
    counts: NewlineCounts,
}

impl Lines {
    fn feed(&mut self, text: &str, out: &mut String) {
        for c in text.chars() {
            if std::mem::take(&mut self.pending_cr) {
                if c == '\n' {
                    self.counts.crlf += 1;
                    self.end(out, "\r\n");
                    continue;
                }
                self.counts.cr += 1;
                self.end(out, "\r");
            }
            match c {
                '\r' => self.pending_cr = true,
                '\n' => {
                    self.counts.lf += 1;
                    self.end(out, "\n");
                }
                other => out.push(other),
            }
        }
    }

    fn finish(&mut self, out: &mut String) {
        if std::mem::take(&mut self.pending_cr) {
            self.counts.cr += 1;
            self.end(out, "\r");
        }
    }

    fn end(&self, out: &mut String, original: &str) {
        out.push_str(match self.target {
            Newline::Keep => original,
            Newline::CrLf => "\r\n",
            Newline::Lf => "\n",
            Newline::Cr => "\r",
        });
    }
}

/// 轉成目的編碼的位元組；寫不出來的字換成 `?` 並記位置。
struct Writer {
    to: TextEncoding,
    encoder: Encoder,
    line: u64,
    column: u64,
    after_cr: bool,
    unmappable: u64,
    places: Vec<BadChar>,
}

impl Writer {
    fn new(to: TextEncoding) -> Self {
        Writer {
            to,
            encoder: encoding_of(to).new_encoder(),
            line: 1,
            column: 1,
            after_cr: false,
            unmappable: 0,
            places: Vec::new(),
        }
    }

    fn advance(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' if self.after_cr => {}
                '\n' | '\r' => {
                    self.line += 1;
                    self.column = 1;
                }
                _ => self.column += 1,
            }
            self.after_cr = c == '\r';
        }
    }

    fn push(&mut self, mut text: &str, out: &mut Vec<u8>) {
        match self.to {
            TextEncoding::Utf8 | TextEncoding::Utf8Bom => {
                self.advance(text);
                out.extend_from_slice(text.as_bytes());
                return;
            }
            // encoding_rs 不寫 UTF-16。
            TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
                self.advance(text);
                for unit in text.encode_utf16() {
                    out.extend_from_slice(&if self.to == TextEncoding::Utf16Le {
                        unit.to_le_bytes()
                    } else {
                        unit.to_be_bytes()
                    });
                }
                return;
            }
            _ => {}
        }
        loop {
            out.reserve(text.len() * 2 + 16);
            let (result, read) = self
                .encoder
                .encode_from_utf8_to_vec_without_replacement(text, out, false);
            let done = &text[..read];
            text = &text[read..];
            match result {
                EncoderResult::InputEmpty => {
                    self.advance(done);
                    return;
                }
                EncoderResult::OutputFull => self.advance(done),
                EncoderResult::Unmappable(ch) => {
                    self.advance(&done[..done.len() - ch.len_utf8()]);
                    self.unmappable += 1;
                    if self.places.len() < PLACES {
                        self.places.push(BadChar {
                            line: self.line,
                            column: self.column,
                            ch,
                        });
                    }
                    self.column += 1;
                    self.after_cr = false;
                    out.push(b'?');
                }
            }
        }
    }
}

struct Pumped {
    newlines: NewlineCounts,
    unreadable: u64,
    unmappable: u64,
    places: Vec<BadChar>,
    head: String,
    whole: bool,
    lines: u64,
}

fn pump(
    path: &Path,
    from: TextEncoding,
    to: TextEncoding,
    newline: Newline,
    meter: &mut Meter,
    mut sink: impl FnMut(&[u8]) -> Result<(), ToolError>,
) -> Result<Pumped, ToolError> {
    let mut lines = Lines {
        target: newline,
        pending_cr: false,
        counts: NewlineCounts::default(),
    };
    let mut writer = Writer::new(to);
    let mut head = String::new();
    let mut whole = true;
    let mut converted = String::new();
    let mut bytes = Vec::new();
    let mut last = '\n';
    sink(bom_of(to))?;
    let unreadable = decode_file(path, from, meter, |text| {
        for c in text.chars() {
            if head.len() >= PREVIEW {
                whole = false;
                break;
            }
            head.push(c);
        }
        last = text.chars().last().unwrap_or(last);
        lines.feed(text, &mut converted);
        writer.push(&converted, &mut bytes);
        sink(&bytes)?;
        converted.clear();
        bytes.clear();
        Ok(())
    })?;
    lines.finish(&mut converted);
    writer.push(&converted, &mut bytes);
    sink(&bytes)?;
    let counts = lines.counts;
    let total = counts.crlf + counts.lf + counts.cr + u64::from(last != '\n' && last != '\r');
    Ok(Pumped {
        newlines: counts,
        unreadable,
        unmappable: writer.unmappable,
        places: writer.places,
        head,
        whole,
        lines: total,
    })
}

/// 轉之前先看：判斷出什麼、開頭長怎樣、有幾個字轉不過去。整個檔案都會走一遍。
pub fn preview(
    path: &Path,
    from: Option<TextEncoding>,
    to: TextEncoding,
    newline: Newline,
    tick: &mut Tick,
) -> Result<TextPreview, ToolError> {
    let mut meter = Meter::new(tick);
    let size = util::metadata(path)
        .map_err(|e| util::failed(path, &e))?
        .len();
    meter.phase(fm_core::t!(tools::reading), 0, size)?;
    let detected = detect_file(path, &mut meter)?;
    let from = from
        .or(detected)
        .ok_or_else(|| ToolError::Failed(fm_core::t!(tools::not_text).into()))?;
    let found = pump(path, from, to, newline, &mut meter, |_| Ok(()))?;
    Ok(TextPreview {
        detected: detected.unwrap_or(from),
        from,
        to,
        newlines: found.newlines,
        text: found.head,
        whole: found.whole,
        lines: found.lines,
        unreadable: found.unreadable,
        unmappable: found.unmappable,
        places: found.places,
    })
}

/// 轉好寫到 `output`。回傳（讀不出來的, 寫不出來的）。
pub(crate) fn convert(
    path: &Path,
    from: TextEncoding,
    to: TextEncoding,
    newline: Newline,
    meter: &mut Meter,
    output: &mut Output,
) -> Result<(u64, u64), ToolError> {
    let found = pump(path, from, to, newline, meter, |bytes| {
        output
            .write(bytes)
            .map_err(|e| ToolError::Failed(fm_core::t!(tools::cant_write(util::why(&e)))))
    })?;
    Ok((found.unreadable, found.unmappable))
}

/// 整個解出來（差異比較用，呼叫端先限制大小）。
pub fn decode_all(bytes: &[u8], from: TextEncoding) -> String {
    let bom = match from {
        TextEncoding::Utf8 => bom_of(TextEncoding::Utf8Bom),
        other => bom_of(other),
    };
    let bytes = bytes.strip_prefix(bom).unwrap_or(bytes);
    let mut out = String::new();
    Reader::new(from).push(bytes, true, &mut out);
    out
}
