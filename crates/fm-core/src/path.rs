//! 路徑文字 ↔ 位置。只看字串，不碰硬碟。

use std::path::{Path, PathBuf};

use crate::api::Location;
use crate::site;

/// 「本機」。
pub fn this_pc() -> &'static str {
    crate::t!(core::path::this_pc)
}

/// 側欄的「最近」。
pub fn recent() -> &'static str {
    crate::t!(core::path::recent)
}

/// 側欄的「資源回收筒」。
pub fn recycle_bin() -> &'static str {
    crate::t!(core::path::recycle_bin)
}

/// 解析網址列打的文字。`env` 查 `%名稱%`。
pub fn parse(input: &str, env: impl Fn(&str) -> Option<String>) -> Result<Location, String> {
    let mut text = input.trim();
    while text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text = text[1..text.len() - 1].trim();
    }
    let text = expand(text.trim_matches('"'), env).replace('/', "\\");
    if text.is_empty() {
        return Err(crate::t!(core::path::enter_path).into());
    }
    // 打哪一種語言的名稱都認。
    if crate::either!(core::path::recycle_bin).contains(&text.as_str()) {
        return Ok(Location::RecycleBin);
    }
    if crate::either!(core::path::recent).contains(&text.as_str()) {
        return Ok(Location::Recent);
    }
    if crate::either!(core::path::this_pc).contains(&text.as_str()) {
        return Ok(Location::ThisPc);
    }
    // 長路徑前置字串照原樣交給後端。
    if text.starts_with(r"\\?\") {
        return Ok(Location::Folder(text.into()));
    }
    if let Some(rest) = text.strip_prefix(r"\\") {
        let parts: Vec<&str> = rest.split('\\').filter(|p| !p.is_empty()).collect();
        return match parts.as_slice() {
            [] => Err(crate::t!(core::path::enter_server).into()),
            [server] => Ok(Location::Server((*server).to_owned())),
            _ => Ok(Location::Folder(format!(r"\\{}", parts.join("\\")).into())),
        };
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_uppercase();
        let rest = &text[2..];
        if !rest.is_empty() && !rest.starts_with('\\') {
            return Err(crate::t!(core::path::missing_backslash(&text, drive)));
        }
        let parts: Vec<&str> = rest.split('\\').filter(|p| !p.is_empty()).collect();
        return Ok(Location::Folder(
            format!(r"{drive}:\{}", parts.join("\\")).into(),
        ));
    }
    Err(crate::t!(core::path::not_full(&text)))
}

/// 展開 `%名稱%`；查不到的保留原樣。
fn expand(text: &str, env: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let found = after
            .find('%')
            .and_then(|end| Some((end, env(&after[..end])?)));
        match found {
            Some((end, value)) => {
                out.push_str(&value);
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 顯示在網址列輸入框與複製路徑用的文字。
pub fn text_of(location: &Location) -> String {
    match location {
        Location::ThisPc => this_pc().into(),
        Location::Recent => recent().into(),
        Location::RecycleBin => recycle_bin().into(),
        Location::Server(server) => format!(r"\\{server}"),
        Location::Folder(path) => path.to_string_lossy().into_owned(),
        // 遠端路徑；起始位置還不知道時是空的。
        Location::Site { path, .. } => path.as_ref().map(ToString::to_string).unwrap_or_default(),
    }
}

/// 分頁與側欄用的短名稱。
pub fn title(location: &Location) -> String {
    match breadcrumbs(location).pop() {
        Some((label, _)) => label,
        None => this_pc().into(),
    }
}

/// 網址列的麵包屑，從最上層到目前位置。
pub fn breadcrumbs(location: &Location) -> Vec<(String, Location)> {
    let root = (this_pc().to_owned(), Location::ThisPc);
    match location {
        Location::ThisPc => vec![root],
        Location::Recent => vec![(recent().to_owned(), Location::Recent)],
        Location::RecycleBin => vec![(recycle_bin().to_owned(), Location::RecycleBin)],
        Location::Server(server) => vec![root, (format!(r"\\{server}"), location.clone())],
        // 連線名稱只有畫面知道，它會換掉第一層。
        Location::Site { id, path } => {
            site::breadcrumbs(crate::t!(core::path::remote), id, path.as_ref())
        }
        Location::Folder(path) => {
            let text = path.to_string_lossy();
            let mut crumbs = vec![root];
            if let Some(rest) = text.strip_prefix(r"\\?\") {
                verbatim_crumbs(rest, &mut crumbs);
            } else if let Some(rest) = text.strip_prefix(r"\\") {
                let mut parts = rest.split('\\').filter(|p| !p.is_empty());
                let Some(server) = parts.next() else {
                    return crumbs;
                };
                crumbs.push((format!(r"\\{server}"), Location::Server(server.into())));
                let mut built = format!(r"\\{server}");
                for part in parts {
                    built = format!("{built}\\{part}");
                    crumbs.push((part.into(), Location::Folder(built.clone().into())));
                }
            } else {
                let mut parts = text.split('\\').filter(|p| !p.is_empty());
                let Some(drive) = parts.next() else {
                    return crumbs;
                };
                let mut built = format!("{drive}\\");
                crumbs.push((drive.into(), Location::Folder(built.clone().into())));
                for part in parts {
                    if !built.ends_with('\\') {
                        built.push('\\');
                    }
                    built.push_str(part);
                    crumbs.push((part.into(), Location::Folder(built.clone().into())));
                }
            }
            crumbs
        }
    }
}

/// `\\?\` 開頭的路徑：前置字串留在每一層裡，伺服器與磁碟照一般路徑分層。
fn verbatim_crumbs(rest: &str, crumbs: &mut Vec<(String, Location)>) {
    let mut parts = rest.split('\\').filter(|p| !p.is_empty()).peekable();
    let Some(first) = parts.next() else {
        return;
    };
    let mut built = if first.eq_ignore_ascii_case("UNC") {
        let Some(server) = parts.next() else {
            return;
        };
        crumbs.push((format!(r"\\{server}"), Location::Server(server.into())));
        format!(r"\\?\UNC\{server}")
    } else {
        let built = format!(r"\\?\{first}");
        let drive = Location::Folder(format!(r"{built}\").into());
        crumbs.push((first.into(), drive));
        built
    };
    for part in parts {
        built = format!(r"{built}\{part}");
        crumbs.push((part.into(), Location::Folder(built.clone().into())));
    }
}

/// 上一層，以及回到上一層後要選中的項目路徑。
pub fn parent(location: &Location) -> Option<(Location, PathBuf)> {
    if let Location::Site { id, path } = location {
        let current = path.as_ref()?;
        let up = current.parent()?;
        return Some((site::location(id, Some(up)), site::key(id, current)));
    }
    let mut crumbs = breadcrumbs(location);
    if crumbs.len() < 2 {
        return None;
    }
    let (_, current) = crumbs.pop()?;
    let (_, parent) = crumbs.pop()?;
    let child = match current {
        Location::ThisPc | Location::Site { .. } | Location::Recent | Location::RecycleBin => {
            return None;
        }
        Location::Server(server) => PathBuf::from(format!(r"\\{server}")),
        Location::Folder(path) => match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
            // 「本機」裡的磁碟是 `C:\`，不帶前置字串。
            Some(rest) if parent == Location::ThisPc => rest.into(),
            _ => path,
        },
    };
    Some((parent, child))
}

/// 監看與釘選只對一般資料夾有意義。
pub fn folder(location: &Location) -> Option<&Path> {
    match location {
        Location::Folder(path) => Some(path),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(name: &str) -> Option<String> {
        name.eq_ignore_ascii_case("USERPROFILE")
            .then(|| r"C:\Users\me".to_owned())
    }

    fn folder_of(input: &str) -> String {
        match parse(input, env) {
            Ok(Location::Folder(path)) => path.to_string_lossy().into_owned(),
            other => panic!("{input}: {other:?}"),
        }
    }

    #[test]
    fn parses_every_supported_form() {
        assert_eq!(folder_of(r"c:\a\b\"), r"C:\a\b");
        assert_eq!(folder_of("D:"), r"D:\");
        assert_eq!(folder_of(r#"  "D:\有 空格"  "#), r"D:\有 空格");
        assert_eq!(
            folder_of(r"%userprofile%\Downloads"),
            r"C:\Users\me\Downloads"
        );
        assert_eq!(folder_of(r"\\nas\share\x"), r"\\nas\share\x");
        assert_eq!(folder_of("//nas/share"), r"\\nas\share");
        assert_eq!(parse(r"\\nas\", env), Ok(Location::Server("nas".into())));
        assert_eq!(parse("本機", env), Ok(Location::ThisPc));
        assert!(parse("abc", env).is_err());
        assert!(parse("C:abc", env).is_err());
        assert!(parse("  ", env).is_err());
        assert!(parse(r"%NOPE%\a", env).is_err());
    }

    #[test]
    fn breadcrumbs_and_parents() {
        let location = Location::Folder(r"\\nas\share\a".into());
        let labels: Vec<String> = breadcrumbs(&location).into_iter().map(|c| c.0).collect();
        assert_eq!(labels, ["本機", r"\\nas", "share", "a"]);

        let (up, child) = parent(&Location::Folder(r"D:\a\b".into())).unwrap();
        assert_eq!(up, Location::Folder(r"D:\a".into()));
        assert_eq!(child, PathBuf::from(r"D:\a\b"));
        let (up, child) = parent(&Location::Folder(r"D:\".into())).unwrap();
        assert_eq!((up, child), (Location::ThisPc, PathBuf::from(r"D:\")));
        let (up, _) = parent(&Location::Folder(r"\\nas\share".into())).unwrap();
        assert_eq!(up, Location::Server("nas".into()));
        assert_eq!(parent(&Location::ThisPc), None);
    }

    #[test]
    fn verbatim_paths_go_up_one_level_at_a_time() {
        let up = |path: &str| parent(&Location::Folder(path.into())).unwrap();
        let folder = |path: &str| Location::Folder(path.into());
        assert_eq!(up(r"\\?\C:\a\b").0, folder(r"\\?\C:\a"));
        assert_eq!(up(r"\\?\C:\a").0, folder(r"\\?\C:\"));
        assert_eq!(up(r"\\?\C:\"), (Location::ThisPc, PathBuf::from(r"C:\")));
        assert_eq!(up(r"\\?\UNC\nas\share\a").0, folder(r"\\?\UNC\nas\share"));
        assert_eq!(up(r"\\?\UNC\nas\share").0, Location::Server("nas".into()));
        let crumbs = breadcrumbs(&folder(r"\\?\C:\a"));
        let labels: Vec<String> = crumbs.into_iter().map(|c| c.0).collect();
        assert_eq!(labels, ["本機", "C:", "a"]);
    }
}
