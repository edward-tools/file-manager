//! 名稱上的安全提示：哪些副檔名是程式或指令檔、哪些名稱看起來像別的東西。只看名稱。

use std::borrow::Cow;

/// 會執行東西的副檔名：遠端下載的「來自網際網路」標記與清單上的小標共用這一份。
const PROGRAM_OR_SCRIPT: &[&str] = &[
    "exe",
    "com",
    "scr",
    "pif",
    "cpl",
    "msi",
    "msp",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "hta",
    "msc",
    "reg",
    "jar",
    "lnk",
    "url",
];

/// 看起來只是拿來看的東西（文件、圖片、影音、壓縮檔）。
const HARMLESS_LOOKING: &[&str] = &[
    "pdf", "doc", "docx", "docm", "xls", "xlsx", "xlsm", "ppt", "pptx", "odt", "ods", "odp", "rtf",
    "txt", "csv", "md", "log", "htm", "html", "xml", "json", "jpg", "jpeg", "png", "gif", "bmp",
    "webp", "tif", "tiff", "heic", "heif", "avif", "svg", "ico", "mp3", "wav", "flac", "m4a",
    "aac", "ogg", "wma", "mp4", "m4v", "mkv", "avi", "mov", "wmv", "webm", "flv", "mpg", "mpeg",
    "3gp", "zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "cab", "iso",
];

/// 另外這些也是大家認得的格式：改名成它們不算陌生。不影響「名稱騙人」的判斷。
const ALSO_FAMILIAR: &[&str] = &[
    "opus",
    "aiff",
    "aif",
    "ts",
    "m2ts",
    "psd",
    "raw",
    "dng",
    "epub",
    "pages",
    "numbers",
    "key",
    "bak",
    "old",
    "tmp",
    "part",
    "crdownload",
    "jfif",
    "jpe",
    "jxl",
    "dib",
    "tga",
    "m4b",
    "m4r",
    "oga",
    "weba",
    "mka",
    "mp2",
    "ac3",
    "amr",
    "mid",
    "midi",
    "ape",
    "wv",
    "caf",
    "ogv",
    "mts",
    "vob",
    "m2v",
    "3g2",
    "asf",
    "mobi",
    "azw",
    "azw3",
    "fb2",
    "djvu",
    "cbz",
    "cbr",
    "xps",
    "oxps",
    "tsv",
    "srt",
    "vtt",
];

/// 大家認得的副檔名（不含點、不分大小寫）：大量改名成這種不提示。
pub fn is_familiar_extension(extension: &str) -> bool {
    listed(HARMLESS_LOOKING, extension) || listed(ALSO_FAMILIAR, extension)
}

/// 左右反轉字元：能讓 `fdp.exe` 看起來像 `exe.pdf`。U+200E、U+200F 正常名稱會有，不算。
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// 存到 Windows 上時，結尾的點與空白會被拿掉，所以先拿掉再看。
fn split_extension(name: &str) -> Option<(&str, &str)> {
    name.trim_end_matches(['.', ' ']).rsplit_once('.')
}

fn listed(list: &[&str], extension: &str) -> bool {
    list.iter().any(|x| x.eq_ignore_ascii_case(extension))
}

/// 這個名稱的檔案打開時會不會執行東西。
pub fn is_program_or_script(name: &str) -> bool {
    split_extension(name).is_some_and(|(_, ext)| listed(PROGRAM_OR_SCRIPT, ext))
}

/// 裡面可能包著程式的檔：看得懂的壓縮檔與光碟、磁碟映像。只用在下載時加標記。
const ARCHIVE_OR_IMAGE: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "tbz", "tbz2", "xz", "txz", "zst", "tzst",
    "iso", "img", "vhd", "vhdx",
];

/// 壓縮檔或映像，含分割檔的每一份（`.7z.001`、`.z01`、`.r00`）。
pub fn is_archive_or_image(name: &str) -> bool {
    let Some((rest, last)) = split_extension(name) else {
        return false;
    };
    if listed(ARCHIVE_OR_IMAGE, last) {
        return true;
    }
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    // ZIP、RAR 的分割檔：`.z01`、`.r00`。
    if let Some(number) = last.strip_prefix(['z', 'Z', 'r', 'R'])
        && number.len() >= 2
        && digits(number)
    {
        return true;
    }
    // 切成 `.001`、`.002`：看前面那個副檔名。
    last.len() == 3
        && digits(last)
        && split_extension(rest).is_some_and(|(_, ext)| listed(ARCHIVE_OR_IMAGE, ext))
}

/// 名稱看起來像文件、圖片，其實不是。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disguise {
    /// `發票.pdf.exe`
    Program,
    /// `報告.doc.lnk`
    Shortcut,
}

/// 只用在檔案；資料夾不要拿來問。
pub fn disguise(name: &str) -> Option<Disguise> {
    let (rest, last) = split_extension(name)?;
    if !listed(PROGRAM_OR_SCRIPT, last) {
        return None;
    }
    let (_, before) = rest.rsplit_once('.')?;
    let before = before.trim_matches(|c: char| c.is_whitespace() || is_bidi_control(c));
    if !listed(HARMLESS_LOOKING, before) {
        return None;
    }
    Some(
        if last.eq_ignore_ascii_case("lnk") || last.eq_ignore_ascii_case("url") {
            Disguise::Shortcut
        } else {
            Disguise::Program
        },
    )
}

/// 名稱裡有沒有左右反轉字元。
pub fn has_bidi_control(name: &str) -> bool {
    name.chars().any(is_bidi_control)
}

/// 顯示用：左右反轉字元換成看得見的代號（`⟨U+202E⟩`）。改名、複製路徑與實際操作仍用原名。
pub fn reveal_bidi(name: &str) -> Cow<'_, str> {
    if !has_bidi_control(name) {
        return Cow::Borrowed(name);
    }
    let mut out = String::with_capacity(name.len() + 8);
    for c in name.chars() {
        if is_bidi_control(c) {
            out.push_str(&format!("⟨U+{:04X}⟩", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// 能拿參數去跑指令的 Windows 工具。
const COMMAND_TOOLS: &[&str] = &[
    "powershell",
    "pwsh",
    "cmd",
    "mshta",
    "wscript",
    "cscript",
    "rundll32",
    "regsvr32",
    "certutil",
    "bitsadmin",
    "msiexec",
];
/// 參數裡連著這麼多個空白就算藏。
const BLANK_RUN: usize = 20;
/// 參數超過這麼多字就算特別長。
const LONG_ARGUMENTS: usize = 1_000;

/// 捷徑要注意的地方。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutWarning {
    RunsCommand,
    ManyBlanks,
    LongArguments,
}

pub fn shortcut_warnings(target: Option<&str>, arguments: &str) -> Vec<ShortcutWarning> {
    let mut found = Vec::new();
    let tool = target.is_some_and(|target| {
        let file = target.rsplit(['\\', '/']).next().unwrap_or(target);
        let file = file.trim_end_matches(['.', ' ']).to_ascii_lowercase();
        COMMAND_TOOLS.contains(&file.strip_suffix(".exe").unwrap_or(&file))
    });
    if tool && !arguments.trim().is_empty() {
        found.push(ShortcutWarning::RunsCommand);
    }
    let mut run = 0;
    let hides = arguments.chars().any(|c| {
        run = if c.is_whitespace() { run + 1 } else { 0 };
        run >= BLANK_RUN || c == '\n' || c == '\r'
    });
    if hides {
        found.push(ShortcutWarning::ManyBlanks);
    }
    if arguments.chars().count() > LONG_ARGUMENTS {
        found.push(ShortcutWarning::LongArguments);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archives_and_images_are_marked_on_download_but_get_no_tag() {
        for name in [
            "a.zip",
            "a.7z",
            "a.RAR",
            "a.tar.gz",
            "a.tzst",
            "a.iso",
            "a.img",
            "a.vhd",
            "a.vhdx",
            "a.part2.rar",
            "a.7z.001",
            "a.zip.002",
            "a.tar.xz.003",
            "a.z01",
            "a.r00",
        ] {
            assert!(is_archive_or_image(name), "{name}");
            assert!(!is_program_or_script(name), "{name}");
        }
        for name in [
            "a.docx",
            "a.jpg",
            "a.mp4.001",
            "a.001",
            "a.z",
            "a.rs",
            "zip",
        ] {
            assert!(!is_archive_or_image(name), "{name}");
        }
        assert_eq!(disguise("照片.jpg.zip"), None);
    }

    #[test]
    fn programs_and_scripts() {
        for name in [
            "a.exe", "B.MSI", "x.ps1", "y.lnk", "z.url", "a.b.jar", "c.exe.", "d.bat ",
        ] {
            assert!(is_program_or_script(name), "{name}");
        }
        for name in ["報告.docx", "a.tar.gz", "exe", "照片.jpg", "a.exe.txt"] {
            assert!(!is_program_or_script(name), "{name}");
        }
    }

    #[test]
    fn what_converters_commonly_write_is_familiar() {
        for ext in [
            "jfif", "JXL", "avif", "heif", "opus", "oga", "m4b", "m4r", "m2ts", "ts", "weba",
            "epub", "mobi", "azw3", "odt", "ods", "odp", "srt",
        ] {
            assert!(is_familiar_extension(ext), "{ext}");
        }
        for ext in ["locked", "encrypted", "crypt", "wncry"] {
            assert!(!is_familiar_extension(ext), "{ext}");
        }
    }

    #[test]
    fn disguised_names() {
        assert_eq!(disguise("發票.pdf.exe"), Some(Disguise::Program));
        assert_eq!(disguise("照片.jpg          .scr"), Some(Disguise::Program));
        assert_eq!(disguise("照片.JPG\u{3000}.Scr"), Some(Disguise::Program));
        assert_eq!(disguise("報告.doc.lnk"), Some(Disguise::Shortcut));
        assert_eq!(disguise("帳單.pdf.url"), Some(Disguise::Shortcut));
        for name in [
            "a.tar.gz",
            "v1.2.exe",
            "報告.docx",
            "setup.exe",
            "jquery.min.js",
            "Visual Studio Code.lnk",
            "a.pdf.zip",
        ] {
            assert_eq!(disguise(name), None, "{name}");
        }
    }

    #[test]
    fn shortcuts_that_run_commands_or_hide_their_arguments() {
        use ShortcutWarning::*;
        let shell = r"C:\Windows\System32\WindowsPowerShell\v1.0\PowerShell.EXE";
        assert_eq!(shortcut_warnings(Some(shell), "-c dir"), vec![RunsCommand]);
        assert_eq!(shortcut_warnings(Some("mshta"), "a.hta"), vec![RunsCommand]);
        // 沒有參數、或一般程式帶參數，都不說。
        assert!(shortcut_warnings(Some(shell), "  ").is_empty());
        assert!(shortcut_warnings(Some(r"C:\app\code.exe"), "--new-window").is_empty());
        assert!(shortcut_warnings(Some(r"C:\tools\mycmd.exe"), "x").is_empty());
        assert!(shortcut_warnings(None, "x").is_empty());
        let blank = |n| format!("a{}b", " ".repeat(n));
        assert!(shortcut_warnings(None, &blank(19)).is_empty());
        assert_eq!(shortcut_warnings(None, &blank(20)), vec![ManyBlanks]);
        assert_eq!(shortcut_warnings(None, "a\nb"), vec![ManyBlanks]);
        assert!(shortcut_warnings(None, &"字".repeat(1_000)).is_empty());
        assert_eq!(
            shortcut_warnings(Some("cmd.exe"), &"x".repeat(1_001)),
            vec![RunsCommand, LongArguments]
        );
    }

    #[test]
    fn only_reversing_characters_are_revealed() {
        assert_eq!(reveal_bidi("a\u{202e}fdp.exe"), "a⟨U+202E⟩fdp.exe");
        assert_eq!(reveal_bidi("\u{2066}x\u{2069}"), "⟨U+2066⟩x⟨U+2069⟩");
        assert_eq!(reveal_bidi("עברית\u{200f}.txt"), "עברית\u{200f}.txt");
        assert!(!has_bidi_control("a\u{200e}b"));
    }
}
