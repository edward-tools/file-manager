//! 這台電腦登記的「新增」文件類型（Word、Excel、點陣圖……）。只讀登錄檔。

use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};

use fm_core::api::{NewFileType, Reply};
use fm_core::ops::NewTemplate;
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, REG_ROUTINE_FLAGS, RRF_RT_REG_BINARY,
    RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_MULTI_SZ, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::WindowsProgramming::DRIVE_REMOTE;
use windows::core::PCWSTR;

use crate::path::wide;
use crate::reply;

/// 檔案總管的「新增」清單實際列哪些副檔名。
const LISTED: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\Discardable\PostSetup\ShellNew";
/// 資料夾、捷徑、媒體櫃另有做法或用不到；文字文件固定排第一，不重複列。
const LEFT_OUT: [&str; 4] = ["folder", ".lnk", ".library-ms", ".txt"];
/// 登錄檔裡直接給內容的，再大就不放進選單。
const LARGEST: usize = 1 << 20;
const REPARSE_POINT: u32 = 0x400;
/// 範本檔案的上限。
pub(crate) const LARGEST_FILE: u64 = 64 << 20;

pub(crate) fn start() -> Reply<Vec<NewFileType>> {
    reply::on_own_thread(|| Ok(types()))
}

fn types() -> Vec<NewFileType> {
    let listed = value(HKEY_CURRENT_USER, LISTED, "Classes", RRF_RT_REG_MULTI_SZ);
    let mut found: Vec<NewFileType> = Vec::new();
    for extension in strings(&listed.unwrap_or_default()) {
        if !extension.starts_with('.') || LEFT_OUT.contains(&extension.to_lowercase().as_str()) {
            continue;
        }
        if let Some(kind) = registered(&extension)
            && !found.iter().any(|f| f.label == kind.label)
        {
            found.push(kind);
        }
    }
    found
}

fn registered(extension: &str) -> Option<NewFileType> {
    let class = text(extension, "").unwrap_or_default();
    let places = [
        (!class.is_empty()).then(|| format!(r"{extension}\{class}\ShellNew")),
        Some(format!(r"{extension}\ShellNew")),
    ];
    let template = places.iter().flatten().find_map(|key| template(key))?;
    let label = text(&class, "").filter(|_| !class.is_empty());
    let label =
        label.unwrap_or_else(|| fm_core::t!(win::new_file_of(&extension[1..].to_uppercase())));
    Some(NewFileType {
        label,
        extension: extension.to_owned(),
        template,
    })
}

/// 一個 `ShellNew` 機碼說的做法；只叫別的程式的（`Command`）不列。
fn template(key: &str) -> Option<NewTemplate> {
    if let Some(name) = text(key, "FileName") {
        return find_template(&name).map(NewTemplate::File);
    }
    if let Some(data) = value(HKEY_CLASSES_ROOT, key, "Data", RRF_RT_REG_BINARY) {
        return (data.len() <= LARGEST).then_some(NewTemplate::Bytes(data));
    }
    value(
        HKEY_CLASSES_ROOT,
        key,
        "NullFile",
        REG_ROUTINE_FLAGS(0xffff),
    )
    .map(|_| NewTemplate::Empty)
}

fn find_template(name: &str) -> Option<PathBuf> {
    let given = Path::new(name);
    let usable = |path: &Path| {
        // 只看檔案本身：捷徑連結、重解析點不跟過去。
        std::fs::symlink_metadata(path).is_ok_and(|m| {
            m.is_file() && m.file_attributes() & REPARSE_POINT == 0 && m.len() <= LARGEST_FILE
        })
    };
    if given.is_absolute() {
        return (is_local(given, drive_type) && usable(given)).then(|| given.to_path_buf());
    }
    // 相對名稱只能是 `Templates` 裡面的；往上跳、跳到根目錄或別的機器的不看。
    if !given
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    [
        ("APPDATA", r"Microsoft\Windows\Templates"),
        ("ProgramData", r"Microsoft\Windows\Templates"),
        ("SystemRoot", "ShellNew"),
    ]
    .iter()
    .filter_map(|(variable, under)| {
        let base = std::env::var_os(variable)?;
        Some(PathBuf::from(base).join(under).join(given))
    })
    .find(|path| is_local(path, drive_type) && usable(path))
}

/// 本機磁碟上的完整路徑。只看字面與磁碟代號的類型，不碰那個檔案：
/// 指到別台機器的範本不可以因為列選單就連過去。
fn is_local(path: &Path, drive_type: impl Fn(u8) -> u32) -> bool {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    matches!(parts.next(), Some(Component::RootDir))
        && parts.all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        && drive_type(letter) != DRIVE_REMOTE
}

fn drive_type(letter: u8) -> u32 {
    let root = wide(format!("{}:\\", char::from(letter)));
    // SAFETY: root 以 0 結尾。
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }
}

fn text(key: &str, name: &str) -> Option<String> {
    let flags = REG_ROUTINE_FLAGS(RRF_RT_REG_SZ.0 | RRF_RT_REG_EXPAND_SZ.0);
    let data = value(HKEY_CLASSES_ROOT, key, name, flags)?;
    strings(&data).into_iter().next()
}

/// UTF-16 的位元組切成一個個字串。
fn strings(data: &[u8]) -> Vec<String> {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    units
        .split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

fn value(root: HKEY, key: &str, name: &str, flags: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let (key, name) = (wide(key), wide(name));
    let mut size = 0u32;
    // SAFETY: 字串以 0 結尾；只問大小。
    let asked = unsafe {
        RegGetValueW(
            root,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            flags,
            None,
            None,
            Some(&mut size),
        )
    };
    if asked.is_err() || size as usize > 4 * LARGEST {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: 緩衝區大小照傳。
    let read = unsafe {
        RegGetValueW(
            root,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            flags,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read.is_err() {
        return None;
    }
    data.truncate(size as usize);
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_this_computer_registers_has_names_and_extensions() {
        // 只讀；每台裝的東西不同，只看拿到的都能用。
        for kind in types() {
            assert!(kind.extension.starts_with('.') && !kind.label.is_empty());
        }
        let utf16: Vec<u8> = ".bmp\0.zip\0\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(strings(&utf16), [".bmp", ".zip"]);
    }

    #[test]
    fn templates_on_other_machines_are_never_touched() {
        // Z: 當作網路磁碟。
        let kind = |letter: u8| if letter == b'Z' { DRIVE_REMOTE } else { 3 };
        let local = |text: &str| is_local(Path::new(text), kind);
        assert!(local(
            r"C:\Program Files\Microsoft Office\root\VFS\Windows\SHELLNEW\EXCEL12.XLSX"
        ));
        for refused in [
            r"\\server\share\blank.docx",
            r"\\?\UNC\server\share\blank.docx",
            r"//server/share/blank.docx",
            r"Z:\blank.docx",
            r"C:\Templates\..\..\blank.docx",
            r"C:blank.docx",
            r"\blank.docx",
            "blank.docx",
        ] {
            assert!(!local(refused), "{refused}");
        }
        assert!(find_template(r"..\..\blank.docx").is_none());
    }
}
