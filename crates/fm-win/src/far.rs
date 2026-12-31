//! 瀏覽時某個位置可不可以去讀。別台電腦上的不讀：Windows 連過去時會送出登入驗證資料，
//! 而位置是捷徑、`desktop.ini` 這些檔案的作者寫的，不是使用者選的。
//!
//! 照舊讀的三種：跟那個檔案同一台伺服器、磁碟機代號、側欄「網路位置」裡的伺服器。
//! 主機名只比字面（不分大小寫）：同一台電腦的名稱、IP、`主機@埠` 算不同的主機。
//! 這裡只做字串判斷與查本機（固定硬碟上的連結指到哪裡），不碰網路。

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use windows::Win32::System::WindowsProgramming::{DRIVE_REMOTE, GetPrivateProfileStringW};
use windows::core::PCWSTR;

use crate::path::{self, Absolute, wide};
use crate::{file_icon, link, places};

/// 連結最多追這麼多層。
const DEPTH: u32 = 8;
/// 圖示寫在內容裡的檔案最多讀這麼多。
const CONTENT_LIMIT: u64 = 2 * 1024 * 1024;
/// 資料夾捷徑（`target.lnk`）。
const FOLDER_SHORTCUT: &str = "{0afaced1-e828-11d1-9187-b532f1e9575d}";

/// 測試用的攔截點：圖示這條路上每一次要交給系統去讀的位置。
#[cfg(test)]
pub(crate) static TOUCHED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn touch(_path: &Path) {
    #[cfg(test)]
    TOUCHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(_path.to_string_lossy().into_owned());
}

/// 檔案內容寫的位置：前後的空白與引號拿掉、環境變數展開。
/// 圖示、縮圖拿內容寫的位置都經過這裡，再交給 `allowed`。
pub(crate) fn written(text: &str) -> PathBuf {
    file_icon::expanded(text.trim().trim_matches('"').trim())
}

/// 這個位置在哪一台伺服器上（小寫）；本機的回 `None`。只查本機的連線表。
pub(crate) fn server_of(file: &Path) -> Option<String> {
    let unc = |found: Option<Absolute>| match found {
        Some(Absolute::Unc { server, .. }) => {
            Some(String::from_utf16_lossy(&server).to_lowercase())
        }
        _ => None,
    };
    match path::absolute(file) {
        Some(Absolute::Drive { letter, .. }) if path::drive_type(letter) == DRIVE_REMOTE => {
            unc(path::mapped_target(letter).and_then(|t| path::absolute(Path::new(&t))))
        }
        other => unc(other),
    }
}

/// `home` 是寫著這個位置的那個檔案所在的伺服器。
pub(crate) fn allowed(target: &Path, home: Option<&str>) -> bool {
    check(target, home, &places::servers, DEPTH)
}

fn check(target: &Path, home: Option<&str>, listed: &dyn Fn() -> Vec<String>, depth: u32) -> bool {
    let text = target.to_string_lossy().replace('/', r"\").to_lowercase();
    // `file:`、網址、NT 寫法一律不讀。
    // `C:\\…` 只是多打一個反斜線的本機路徑，不是網址。
    let url = text.match_indices(r":\\").any(|(at, _)| at != 1);
    if text.starts_with("file:") || url || text.starts_with(r"\??\") {
        return text.starts_with(r"\??\volume{");
    }
    match path::absolute(target) {
        // 相對路徑照舊；`\\.\` 這類不讀。
        None => !text.starts_with(r"\\"),
        Some(Absolute::Verbatim(_)) => text.starts_with(r"\\?\volume{"),
        Some(Absolute::Unc { server, .. }) => {
            let server = String::from_utf16_lossy(&server).to_lowercase();
            home == Some(server.as_str()) || listed().contains(&server)
        }
        Some(found @ Absolute::Drive { letter, .. }) => {
            path::drive_type(letter) == DRIVE_REMOTE
                || links_allowed(&found.plain(), home, listed, depth)
        }
    }
}

/// 固定硬碟上的路徑中間可能有指到別台電腦的連結。
fn links_allowed(
    file: &Path,
    home: Option<&str>,
    listed: &dyn Fn() -> Vec<String>,
    depth: u32,
) -> bool {
    let mut walked = PathBuf::new();
    let mut parts = file.components();
    while let Some(part) = parts.next() {
        walked.push(part);
        if !matches!(part, Component::Normal(_)) {
            continue;
        }
        // 前面各層都確認過了；這一步只看項目本身，不跟過去。
        let Ok(found) = std::fs::symlink_metadata(&walked) else {
            return true;
        };
        if !found.file_type().is_symlink() {
            continue;
        }
        let Ok(to) = std::fs::read_link(&walked) else {
            return false;
        };
        let from = walked.parent().unwrap_or(&walked);
        let next = from.join(to).join(parts.as_path());
        return depth > 0 && check(&next, home, listed, depth - 1);
    }
    true
}

/// `folder` 的自訂圖示會不會讓系統去讀別台電腦。
pub(crate) fn folder_reaches(folder: &Path, home: Option<&str>) -> bool {
    let ini = folder.join("desktop.ini");
    let Some(absolute) = path::absolute(&ini) else {
        return false;
    };
    touch(&ini);
    if link::refuse(&absolute.verbatim()).is_err() {
        // 沒有這個檔就沒事；是連結的不讓系統跟過去。
        return std::fs::symlink_metadata(absolute.verbatim()).is_ok_and(|m| m.is_symlink());
    }
    let ini = wide(absolute.plain());
    let value = |key: &str| {
        let (section, key) = (wide(".ShellClassInfo"), wide(key));
        let mut buffer = [0u16; 1024];
        // SAFETY: 字串都以 0 結尾；緩衝區由綁定帶長度。
        let length = unsafe {
            GetPrivateProfileStringW(
                PCWSTR(section.as_ptr()),
                PCWSTR(key.as_ptr()),
                None,
                Some(&mut buffer),
                PCWSTR(ini.as_ptr()),
            )
        };
        let text = String::from_utf16_lossy(&buffer[..length as usize]);
        text.trim().trim_matches('"').to_owned()
    };
    let resource = value("IconResource");
    let resource = match resource.rsplit_once(',') {
        Some((file, index)) if index.trim().parse::<i32>().is_ok() => file.trim_matches('"'),
        _ => &resource,
    };
    // 先看寫的原樣（`\??\UNC\…` 接到資料夾後面會看起來像本機路徑），接好再看一次。
    let far = |text: &str| {
        let own = written(text);
        !text.is_empty() && !(allowed(&own, home) && allowed(&folder.join(&own), home))
    };
    if far(resource) || far(&value("IconFile")) {
        return true;
    }
    let shortcut = [value("CLSID"), value("CLSID2")]
        .iter()
        .any(|id| id.eq_ignore_ascii_case(FOLDER_SHORTCUT));
    shortcut && target_reaches(&folder.join("target.lnk"), home)
}

/// `target.lnk` 自己可能是指到別台電腦的連結：打開它之前先看它本身。
fn target_reaches(file: &Path, home: Option<&str>) -> bool {
    !allowed(file, home) || file_icon::shortcut_reaches(file, home)
}

fn content(file: &Path) -> Option<String> {
    let absolute = path::absolute(file)?;
    touch(file);
    let mut bytes = Vec::new();
    link::open(&absolute.verbatim())
        .ok()?
        .take(CONTENT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    // 沒讀完就不知道後面寫了什麼。
    (bytes.len() as u64 <= CONTENT_LIMIT).then(|| file_icon::decoded(&bytes))
}

/// 向系統問 `file` 的圖示，會不會因為檔案內容寫的位置而讀別台電腦。
/// `file` 本身要先確認過可以讀。
pub(crate) fn item_reaches(file: &Path, directory: bool, home: Option<&str>) -> bool {
    if directory {
        return folder_reaches(file, home);
    }
    let extension = file
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let far = |text: &str| !allowed(&written(text), home);
    match extension.as_str() {
        "url" => content(file).is_none_or(|text| {
            text.lines()
                .filter_map(|line| line.trim().split_once('='))
                .filter(|(key, _)| key.trim().eq_ignore_ascii_case("IconFile"))
                .any(|(_, value)| !value.trim().is_empty() && far(value))
        }),
        // 主控台檔案的圖示寫在 `<Icon File="…">`；看不懂的（舊的二進位格式、別的寫法）一律用類型圖示。
        "msc" => content(file)
            .and_then(|text| msc_icons(&text))
            .is_none_or(|icons| icons.iter().any(|icon| far(icon))),
        // 圖示寫在內容裡、少見的類型：一律用類型圖示。
        "scf" | "library-ms" | "searchconnector-ms" | "website" => true,
        _ => false,
    }
}

/// `.msc` 裡寫的圖示檔；不是預期中的單純寫法就是 `None`。不是 XML 解析器。
fn msc_icons(text: &str) -> Option<Vec<String>> {
    let text = text.trim_start_matches('\u{feff}');
    // 註解、CDATA、自訂實體都可能讓看到的跟系統讀到的不一樣。
    if !text.starts_with("<?xml") || text.contains("<!") {
        return None;
    }
    let mut icons = Vec::new();
    // ASCII 轉小寫不改位元組位置。
    for (at, _) in text.to_ascii_lowercase().match_indices("<icon") {
        let mut rest = &text[at + "<icon".len()..];
        if rest.starts_with(|c: char| c.is_alphanumeric() || "_-.:".contains(c)) {
            continue;
        }
        loop {
            rest = rest.trim_start();
            if rest.starts_with('>') || rest.starts_with("/>") {
                break;
            }
            let (name, after) = rest.split_once('=')?;
            let name = name.trim_end();
            if name.is_empty() || !name.chars().all(char::is_alphanumeric) {
                return None;
            }
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, after) = after[1..].split_once(quote)?;
            if name.eq_ignore_ascii_case("File") {
                if value.replace("&amp;", "").contains('&') {
                    return None;
                }
                icons.push(value.replace("&amp;", "&"));
            }
            rest = after;
        }
    }
    Some(icons)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(target: &str, home: Option<&str>) -> bool {
        check(Path::new(target), home, &|| vec!["listed".into()], DEPTH)
    }

    #[test]
    fn only_the_three_chosen_kinds_of_network_places_are_read() {
        for no in [
            r"\\other\share\a.ico",
            r"//other/share/a.ico",
            r"\\other@80\share\a.ico",
            r"\\other@SSL@443\DavWWWRoot\a.ico",
            r"\\?\UNC\other\share\a.ico",
            r"\\?\unc\other\share",
            r"//?/UNC/other/share",
            r"\\.\UNC\other\share",
            r"\??\UNC\other\share",
            r"\\?\GLOBALROOT\Device\Mup\other\share",
            "file://other/share/a.ico",
            "FILE:////other/share/a.ico",
            r"file:\\other\a.ico",
            "http://other/a.ico",
            r"\\127.0.0.1\share\a.ico",
            r"\\listed@80\share\a.ico",
        ] {
            assert!(!ask(no, Some("home")), "{no}");
        }
        for yes in [
            r"\\HOME\share\a.ico",
            r"\\Listed\share\a.ico",
            r"\\?\UNC\home\share\a.ico",
            r"C:\Windows\System32\shell32.dll",
            "shell32.dll",
            r"\Windows\notepad.exe",
            r"C:\\Windows\\notepad.exe",
        ] {
            assert!(ask(yes, Some("home")), "{yes}");
        }
        assert!(!ask(r"\\home\share\a.ico", None));
    }

    /// 要打開的檔案本身先檢查；打不開的不當成安全。
    #[test]
    fn a_file_is_checked_before_it_is_opened() {
        let elsewhere = Path::new(r"\\127.0.0.1\fm-far-share\target.lnk");
        assert!(target_reaches(elsewhere, None));
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-file.url");
        assert!(item_reaches(&missing, false, None));
    }

    #[test]
    fn a_folder_icon_is_judged_as_written_before_joining() {
        let root = tempfile::tempdir().unwrap();
        for icon in [
            r"\??\UNC\127.0.0.1\fm-far-share\a.ico",
            r"\\?\UNC\127.0.0.1\fm-far-share\a.ico",
        ] {
            let ini = format!("[.ShellClassInfo]\r\nIconResource={icon},0\r\n");
            std::fs::write(root.path().join("desktop.ini"), ini).unwrap();
            assert!(folder_reaches(root.path(), None), "{icon}");
        }
        let ini = "[.ShellClassInfo]\r\nIconResource=a.ico,0\r\n";
        std::fs::write(root.path().join("desktop.ini"), ini).unwrap();
        assert!(!folder_reaches(root.path(), None));
    }

    #[test]
    fn every_way_of_writing_an_icon_is_read_or_given_up() {
        let root = tempfile::tempdir().unwrap();
        let reaches = |name: &str, text: &str| {
            let file = root.path().join(name);
            std::fs::write(&file, text).unwrap();
            item_reaches(&file, false, None)
        };
        let far = r"\\127.0.0.1\fm-far-share\a.ico";
        let near = r"C:\Windows\a.ico";
        for (tag, out) in [
            (format!("<Icon File='{far}'/>"), true),
            (format!("<Icon Index=\"0\"\r\n  File=\"{far}\"/>"), true),
            (format!("<icon\tFILE = \"{far}\">"), true),
            (format!("<Icon File=\" {far} \"/>"), true),
            (format!("<Icon File={near}/>"), true),
            ("<Icon File=\"&#92;&#92;host\"/>".to_owned(), true),
            (format!("<!-- --><Icon File=\"{near}\"/>"), true),
            (format!("<Icon Index=\"0\" File=\"{near}\">"), false),
            (format!("<Icon File='{near}'/><Icons/>"), false),
        ] {
            let text = format!("<?xml version=\"1.0\"?>\r\n<X>{tag}</X>");
            assert_eq!(reaches("a.msc", &text), out, "{tag}");
        }
        for (value, out) in [
            (format!("\"{far}\""), true),
            (format!("  {far}  "), true),
            (format!("\"{near}\""), false),
        ] {
            let text = format!("[InternetShortcut]\r\nIconFile = {value}\r\n");
            assert_eq!(reaches("a.url", &text), out, "{value}");
        }
    }

    #[test]
    fn a_file_too_long_to_read_whole_gets_no_icon() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.url");
        let mut text = "[InternetShortcut]\r\n".to_owned();
        std::fs::write(&file, &text).unwrap();
        assert!(!item_reaches(&file, false, None));
        text.push_str(&";\r\n".repeat(CONTENT_LIMIT as usize / 3 + 1));
        text.push_str("IconFile=\\\\127.0.0.1\\fm-far-share\\a.ico\r\n");
        std::fs::write(&file, &text).unwrap();
        assert!(item_reaches(&file, false, None));
    }

    #[test]
    fn what_expands_to_another_computer_counts() {
        // 不改行程的環境變數：展開後的字串照樣要擋。
        let expanded = file_icon::expanded("%FM_NO_SUCH%");
        assert_eq!(expanded, Path::new("%FM_NO_SUCH%"));
        let lookup = |name: &str| (name == "x").then(|| r"\\other\share".to_owned());
        assert!(!ask(&file_icon::expand(r"%x%\a.ico", lookup), None));
    }
}
