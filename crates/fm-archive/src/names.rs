//! 壓縮檔裡的名稱能不能寫到硬碟上。
//!
//! 一段一段檢查；任何一段不行，整個項目就不解。

use fm_core::t;
use std::ffi::OsStr;

use fm_core::rename_many::name_problem;

/// 合格的名稱拆成一段一段；`.` 與空段略過。`Err` 是給使用者看的原因。
pub fn segments(raw: &str) -> Result<Vec<String>, String> {
    let text = raw.replace('\\', "/");
    if text.starts_with("//") {
        return Err(t!(archive::network_path).into());
    }
    if text.starts_with('/') {
        return Err(t!(archive::absolute_path).into());
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(t!(archive::drive_letter).into());
    }
    let mut parts = Vec::new();
    for part in text.split('/') {
        match part {
            "" | "." => continue,
            ".." => return Err(t!(archive::climbs_out).into()),
            _ => {}
        }
        if part.contains(':') {
            return Err(t!(archive::bad_part(part, t!(archive::colon_name))));
        }
        if let Some(problem) = name_problem(OsStr::new(part)) {
            return Err(t!(archive::bad_part(part, &problem.to_string())));
        }
        parts.push(part.to_string());
    }
    if parts.is_empty() {
        return Err(t!(archive::no_name).into());
    }
    Ok(parts)
}

/// Windows 比對檔名不分大小寫：用來找只差大小寫的同名項目。
pub fn fold(path: &str) -> String {
    path.chars().flat_map(char::to_uppercase).collect()
}

/// 「名稱 (2).副檔名」。資料夾與開頭是點的名稱不拆。
pub fn numbered(name: &str, folder: bool, n: u32) -> String {
    let tail = format!(" ({n})");
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 && !folder => name.split_at(at),
        _ => (name, ""),
    };
    // 超過檔名長度上限就縮短主檔名。
    let room = 255usize.saturating_sub(tail.len() + extension.encode_utf16().count());
    let mut used = 0;
    let stem: String = stem
        .chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= room.max(1)
        })
        .collect();
    format!("{stem}{tail}{extension}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_every_way_out() {
        for name in [
            "../a",
            "a/../../b",
            "..\\a",
            "/a",
            "\\a",
            "\\\\server\\share\\a",
            "//server/share",
            "C:\\a",
            "c:a",
            "a.txt:x",
            "dir/a.txt:Zone.Identifier",
            "CON",
            "x/CON.txt",
            "com1.log",
            "a.",
            "a ",
            "dir./a",
            "a\u{1}b",
            "a\nb",
            "a*",
            "a?",
            "a<b",
            "a|b",
            "a\"b",
            "",
            "./",
            "...",
        ] {
            assert!(segments(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn keeps_ordinary_names() {
        assert_eq!(segments("a/b/c.txt").unwrap(), ["a", "b", "c.txt"]);
        assert_eq!(segments("./a//b/").unwrap(), ["a", "b"]);
        assert_eq!(
            segments("資料夾\\檔 😀.txt").unwrap(),
            ["資料夾", "檔 😀.txt"]
        );
        assert_eq!(segments(".env").unwrap(), [".env"]);
    }

    #[test]
    fn numbering_and_folding() {
        assert_eq!(numbered("a.txt", false, 2), "a (2).txt");
        assert_eq!(numbered("a.b", true, 3), "a.b (3)");
        assert_eq!(numbered(".env", false, 2), ".env (2)");
        assert_eq!(fold("Abc/é.TXT"), fold("aBC/É.txt"));
    }
}
