//! 檔名：`Content-Disposition` → 網址最後一段 → `download`，
//! 清成「單獨一個檔名」，絕不寫到選定資料夾以外。純邏輯。
//! 保留名稱的規則與 `fm-win/src/ops/names.rs` 相同。

use std::path::{Component, Path};

use crate::url::percent_bytes;

/// 比 NTFS 的 255 少一截，留給「 (999)」與「.fmdl.json」。
pub const LONGEST: usize = 200;
const LONGEST_EXTENSION: usize = 24;
const FALLBACK: &str = "download";

/// 挑出檔名並清洗。`disposition` 是整個標頭值，`segment` 是最後網址的最後一段（已解碼）。
pub fn choose(disposition: Option<&str>, segment: &str) -> String {
    disposition
        .and_then(from_disposition)
        .and_then(|name| clean(&name))
        .or_else(|| clean(segment))
        .unwrap_or_else(|| FALLBACK.to_string())
}

/// `filename*`（RFC 5987）優先於 `filename`。
pub fn from_disposition(value: &str) -> Option<String> {
    let mut plain = None;
    for (key, value) in parameters(value) {
        match key.as_str() {
            "filename*" => {
                if let Some(name) = extended(&value) {
                    return Some(name);
                }
            }
            "filename" => plain = plain.or(Some(recode(&value))),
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
        _ => None,
    }
}

/// 很多伺服器直接塞 UTF-8 位元組進標頭，傳輸層把每個位元組當一個字。
fn recode(value: &str) -> String {
    let bytes: Option<Vec<u8>> = value.chars().map(|c| u8::try_from(c).ok()).collect();
    bytes
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_else(|| value.to_string())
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
    fn disposition_forms() {
        let get = |h: &str| choose(Some(h), "from-url.bin");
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
        assert_eq!(choose(None, "..%2F"), "..%2F");
        assert_eq!(choose(None, "a/.."), FALLBACK);
        assert_eq!(numbered("a.tar.gz", 1), "a.tar (1).gz");
        assert_eq!(numbered(".env", 2), ".env (2)");
    }
}
