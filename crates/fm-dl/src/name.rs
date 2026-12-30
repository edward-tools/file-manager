//! 檔名：`Content-Disposition` → 網址最後一段 → `download`，
//! 清成「單獨一個檔名」，絕不寫到選定資料夾以外。純邏輯。
//! 保留名稱的規則與 `fm-win/src/ops/names.rs` 相同。

use std::path::{Component, Path};
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Globalization::{CP_ACP, MB_ERR_INVALID_CHARS, MultiByteToWideChar};

use crate::url::percent_bytes;

/// 比 NTFS 的 255 少一截，留給「 (999)」與「.fmdl.json」。
pub const LONGEST: usize = 200;
const LONGEST_EXTENSION: usize = 24;
const FALLBACK: &str = "download";

/// 挑出檔名並清洗。`disposition` 是整個標頭值，`segment` 是最後網址的最後一段（已解碼），
/// 伺服器沒給檔名、網址那一段又沒有副檔名時，依 `kind`（`Content-Type`）補上。
pub fn choose(disposition: Option<&str>, segment: &str, kind: Option<&str>) -> String {
    if let Some(name) = disposition
        .and_then(from_disposition)
        .and_then(|name| clean(&name))
    {
        return name;
    }
    let name = clean(segment).unwrap_or_else(|| FALLBACK.to_string());
    if has_extension(&name) {
        return name;
    }
    clean(&format!("{name}{}", extension(kind))).unwrap_or(name)
}

/// 最後一個點後面像副檔名（短的英數字、至少一個字母）。`tool-1.2.3` 不算。
fn has_extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, end)| {
        (1..=10).contains(&end.len())
            && end.bytes().all(|b| b.is_ascii_alphanumeric())
            && end.bytes().any(|b| b.is_ascii_alphabetic())
    })
}

/// `Content-Type` 去掉參數、轉小寫。
pub fn media_type(kind: Option<&str>) -> String {
    let kind = kind.unwrap_or("").split(';').next().unwrap_or("");
    kind.trim().to_ascii_lowercase()
}

/// 常見類型的副檔名。指令檔與意思不明確的類型（`x-msdownload`、`octet-stream`）不猜。
fn extension(kind: Option<&str>) -> &'static str {
    match media_type(kind).as_str() {
        "application/pdf" => ".pdf",
        "application/zip" | "application/x-zip-compressed" => ".zip",
        "application/x-7z-compressed" => ".7z",
        "application/vnd.rar" | "application/x-rar-compressed" => ".rar",
        "application/gzip" | "application/x-gzip" => ".gz",
        "application/json" => ".json",
        "application/xml" | "text/xml" => ".xml",
        "text/plain" => ".txt",
        "text/csv" => ".csv",
        "text/html" | "application/xhtml+xml" => ".html",
        "image/jpeg" => ".jpg",
        "image/png" => ".png",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "application/vnd.microsoft.portable-executable" => ".exe",
        "application/x-msi" => ".msi",
        "audio/mpeg" => ".mp3",
        "audio/mp4" => ".m4a",
        "video/mp4" => ".mp4",
        "application/msword" => ".doc",
        "application/vnd.ms-excel" => ".xls",
        "application/vnd.ms-powerpoint" => ".ppt",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => ".docx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => ".xlsx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => ".pptx",
        "application/vnd.oasis.opendocument.text" => ".odt",
        "application/vnd.oasis.opendocument.spreadsheet" => ".ods",
        _ => "",
    }
}

/// `filename*`（RFC 5987）優先於 `filename`。
/// 整個標頭先照 UTF-8、Big5 解開再切參數：Big5 有些字的第二個位元組是反斜線。
pub fn from_disposition(value: &str) -> Option<String> {
    let mut plain = None;
    for (key, value) in parameters(&recode(value)) {
        match key.as_str() {
            "filename*" => {
                if let Some(name) = extended(&value) {
                    return Some(name);
                }
            }
            "filename" => plain = plain.or_else(|| Some(unescape(value))),
            _ => {}
        }
    }
    plain
}

/// 以 `;` 分開的 `key=value`；引號內的 `;` 不算分隔，`\"` 是引號本身。
fn parameters(header: &str) -> Vec<(String, String)> {
    let mut parts = vec![String::new()];
    let mut quoted = false;
    let mut chars = header.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            // 只解開引號與反斜線；其他反斜線照留，交給清洗當路徑處理。
            '\\' if quoted => match chars.next() {
                Some(next @ ('"' | '\\')) => push(&mut parts, next),
                Some(next) => {
                    push(&mut parts, '\\');
                    push(&mut parts, next);
                }
                None => {}
            },
            ';' if !quoted => parts.push(String::new()),
            _ => push(&mut parts, c),
        }
    }
    parts
        .iter()
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect()
}

fn push(parts: &mut [String], c: char) {
    if let Some(last) = parts.last_mut() {
        last.push(c);
    }
}

fn extended(value: &str) -> Option<String> {
    let mut pieces = value.splitn(3, '\'');
    let charset = pieces.next()?.to_ascii_lowercase();
    let _language = pieces.next()?;
    let bytes = percent_bytes(pieces.next()?);
    match charset.as_str() {
        "utf-8" => String::from_utf8(bytes).ok(),
        "iso-8859-1" => Some(bytes.into_iter().map(char::from).collect()),
        "big5" => big5(&bytes),
        _ => None,
    }
}

/// 解沒標編碼的檔名用的字碼頁；平常是 Windows 目前的 ANSI 字碼頁。
static CODE_PAGE: AtomicU32 = AtomicU32::new(CP_ACP);

/// 測試指定字碼頁，結果才不跟著執行的電腦變。
pub fn set_code_page(page: u32) {
    CODE_PAGE.store(page, Ordering::SeqCst);
}

/// 沒講編碼時：UTF-8，再來系統的 ANSI 字碼頁；解不完整而且看起來像中文才用 Big5，
/// 都不是回 `None`（保留原字）。
pub fn decode(bytes: &[u8]) -> Option<String> {
    decode_with(bytes, CODE_PAGE.load(Ordering::SeqCst))
}

fn decode_with(bytes: &[u8], page: u32) -> Option<String> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_string());
    }
    ansi(bytes, page).or_else(|| looks_chinese(bytes).then(|| big5(bytes)).flatten())
}

/// 整串都解得開才算：有不合法的位元組，或解出控制字元、造字區都不算。
fn ansi(bytes: &[u8], page: u32) -> Option<String> {
    // SAFETY: 輸入是切片；不給輸出緩衝區只問長度。
    let length = unsafe { MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, bytes, None) };
    let mut wide = vec![0u16; usize::try_from(length).ok().filter(|&n| n > 0)?];
    // SAFETY: 輸出緩衝區長度由切片帶入。
    let written =
        unsafe { MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide)) };
    let text = String::from_utf16(wide.get(..usize::try_from(written).ok()?)?).ok()?;
    let odd = |c| matches!(c, '\u{80}'..='\u{9f}' | '\u{e000}'..='\u{f8ff}' | '\u{fffd}');
    (!text.is_empty() && !text.contains(odd)).then_some(text)
}

fn big5(bytes: &[u8]) -> Option<String> {
    encoding_rs::BIG5
        .decode_without_bom_handling_and_without_replacement(bytes)
        .map(std::borrow::Cow::into_owned)
}

/// 西歐檔名（`café_menu.pdf`）照 Big5 也常解得開，只是解出冷僻字；
/// 多數是常用字（Big5 的 `A1`～`C6` 區）才當中文。
/// 單獨一個大寫重音字母接英文字母（`Ärger`）也會落在常用區，不算。
fn looks_chinese(bytes: &[u8]) -> bool {
    let mut pairs = Vec::new();
    let mut at = 0;
    while at + 1 < bytes.len() {
        if bytes[at] >= 0x81 {
            pairs.push(at);
            at += 2;
        } else {
            at += 1;
        }
    }
    let common = pairs.iter().filter(|&&at| {
        let (lead, trail) = (bytes[at], bytes[at + 1]);
        let alone = !pairs.iter().any(|&o| o + 2 == at || at + 2 == o);
        (0xa1..=0xc6).contains(&lead) && !(alone && lead >= 0xc0 && trail.is_ascii_alphabetic())
    });
    common.count() * 2 > pairs.len()
}

/// 很多伺服器直接塞 UTF-8 或 Big5 位元組進標頭，傳輸層把每個位元組當一個字。
pub fn recode(value: &str) -> String {
    let bytes: Option<Vec<u8>> = value.chars().map(|c| u8::try_from(c).ok()).collect();
    bytes
        .and_then(|b| decode(&b))
        .unwrap_or_else(|| value.to_string())
}

/// `filename="%E4%B8%AD.zip"` 這種百分比編碼；解出來不成字就照原樣。
fn unescape(value: String) -> String {
    let bytes = percent_bytes(&value);
    if bytes == value.as_bytes() {
        return value;
    }
    decode(&bytes).unwrap_or(value)
}

fn forbidden(c: char) -> bool {
    c.is_control() || "<>:\"|?*".contains(c)
}

/// 看不見、會讓畫面上的副檔名騙人的方向控制與零寬字元。
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{061c}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
    )
}

/// 清成可以用的單一檔名；清完什麼都不剩就是 `None`。
pub fn clean(raw: &str) -> Option<String> {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let replaced: String = last
        .chars()
        .filter(|c| !invisible(*c))
        .map(|c| if forbidden(c) { '_' } else { c })
        .collect();
    let mut name = trim(&shorten(trim(&replaced), LONGEST)).to_string();
    if reserved(&name) {
        name.insert(0, '_');
    }
    is_single_component(&name).then_some(name)
}

fn trim(name: &str) -> &str {
    name.trim_start().trim_end_matches([' ', '.'])
}

fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end();
    let upper = stem.to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&upper.as_str()) {
        return true;
    }
    let digit = upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"));
    digit.is_some_and(|d| {
        d.chars().count() == 1 && d.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c))
    })
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// 依 UTF-16 長度截短，盡量保住副檔名，不切壞字。
fn shorten(name: &str, limit: usize) -> String {
    if units(name) <= limit {
        return name.to_string();
    }
    let dot = name.rfind('.').filter(|&at| at > 0);
    let (stem, extension) = match dot {
        Some(at) if units(&name[at..]) <= LONGEST_EXTENSION => name.split_at(at),
        _ => (name, ""),
    };
    let mut room = limit - units(extension);
    let kept: String = stem
        .chars()
        .take_while(|c| {
            let fits = c.len_utf16() <= room;
            room = room.saturating_sub(c.len_utf16());
            fits
        })
        .collect();
    format!("{kept}{extension}")
}

/// 最後一道把關：剛好是一個一般檔名，不是路徑、磁碟、`.`、`..`。
pub fn is_single_component(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(part)) if part == name)
        && parts.next().is_none()
        && !name.contains(['/', '\\', ':', '\0'])
}

/// 同名時的第 `n` 個候選：`名稱 (n).副檔名`；0 是原名。
pub fn numbered(name: &str, n: u32) -> String {
    if n == 0 {
        return name.to_string();
    }
    match name.rfind('.').filter(|&at| at > 0) {
        Some(at) => format!("{} ({n}){}", &name[..at], &name[at..]),
        None => format!("{name} ({n})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_names_stay_inside_the_folder() {
        let cases = [
            (r"..\..\x", "x"),
            ("../../x", "x"),
            (r"C:\x", "x"),
            ("C:x", "C_x"),
            (r"\\server\share\x", "x"),
            ("CON", "_CON"),
            ("con.txt", "_con.txt"),
            ("Lpt¹ .log", "_Lpt¹ .log"),
            ("a:b", "a_b"),
            ("a.txt::$DATA", "a.txt__$DATA"),
            ("name. . ", "name"),
            ("  lead", "lead"),
            ("a\u{1}\r\nb", "a___b"),
            ("x\u{202e}fdp.exe", "xfdp.exe"),
            ("a<b>c|d?e*f\"g", "a_b_c_d_e_f_g"),
        ];
        for (raw, expected) in cases {
            assert_eq!(clean(raw).as_deref(), Some(expected), "{raw:?}");
        }
        for empty in ["", ".", "..", "...", "   ", "dir/", r"a\..", "\u{202e}"] {
            assert_eq!(clean(empty), None, "{empty:?}");
        }
    }

    #[test]
    fn long_names_are_cut_but_keep_the_extension() {
        let long = format!("{}.tar.gz", "長".repeat(400));
        let cut = clean(&long).unwrap();
        assert_eq!(units(&cut), LONGEST);
        assert!(cut.ends_with(".gz"));
        let emoji = clean(&"😀".repeat(300)).unwrap();
        assert!(units(&emoji) <= LONGEST && emoji.chars().all(|c| c == '😀'));
        let odd = clean(&format!("a.{}", "b".repeat(300))).unwrap();
        assert_eq!(units(&odd), LONGEST);
    }

    #[test]
    fn unlabelled_bytes_use_the_given_code_page_first() {
        let text = |bytes: &[u8], page| decode_with(bytes, page);
        // 「龍」是 `C0 73`，只看位元組分不出是不是西歐文字。
        assert_eq!(text(b"\xc0\x73.zip", 950).as_deref(), Some("龍.zip"));
        assert_eq!(text(b"caf\xe9.pdf", 1252).as_deref(), Some("café.pdf"));
        // `E9` 後面接 `.` 在 950 解不完整，退回原本的判斷。
        assert_eq!(text(b"caf\xe9.pdf", 950), None);
        assert_eq!(text(b"\xa4\xa4.txt", 65001).as_deref(), Some("中.txt"));
        assert_eq!(text("中.txt".as_bytes(), 1252).as_deref(), Some("中.txt"));
    }

    #[test]
    fn disposition_forms() {
        let get = |h: &str| choose(Some(h), "from-url.bin", None);
        assert_eq!(get("attachment; filename=\"a b;c.txt\""), "a b;c.txt");
        assert_eq!(get("attachment; filename=plain.zip"), "plain.zip");
        assert_eq!(
            get("attachment; filename=\"no.txt\"; filename*=UTF-8''%E4%B8%AD.txt"),
            "中.txt"
        );
        assert_eq!(get("attachment; FileName*=iso-8859-1''%E9.txt"), "é.txt");
        let raw: String = "中.txt".bytes().map(char::from).collect();
        assert_eq!(get(&format!("attachment; filename=\"{raw}\"")), "中.txt");
        assert_eq!(get(r#"attachment; filename="..\..\evil""#), "evil");
        assert_eq!(get("attachment; filename*=UTF-8''..%2F..%5Cup"), "up");
        assert_eq!(get("attachment; filename=\"q\\\"x\""), "q_x");
        assert_eq!(get("attachment; filename=\"..\""), "from-url.bin");
        assert_eq!(get("inline"), "from-url.bin");
        assert_eq!(choose(None, "..%2F", None), "..%2F");
        assert_eq!(choose(None, "a/..", None), FALLBACK);
        assert_eq!(numbered("a.tar.gz", 1), "a.tar (1).gz");
        assert_eq!(numbered(".env", 2), ".env (2)");
    }
}
