//! 新式（`IExplorerCommand`）的右鍵項目：傳統選單裡沒有它們。
//!
//! Windows 沒有「列出別人的新式項目」的 API；公開的做法是讀各套件宣告的資訊清單
//! （`windows.fileExplorerContextMenus`），再用公開的 COM 介面叫出來。只讀登錄檔與清單。
//!
//! 只在工作行程裡執行。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fm_core::shell_menu::{MenuImage, MenuQuery, ShellItem};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    ECF_HASSUBCOMMANDS, ECF_ISSEPARATOR, ECS_CHECKBOX, ECS_CHECKED, ECS_DISABLED, ECS_HIDDEN,
    ECS_RADIOCHECK, IExplorerCommand, IShellItemArray, SHCreateShellItemArrayFromIDLists,
    SHDefExtractIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};
use windows::core::{GUID, PCWSTR, PWSTR};

use crate::bitmap;
use crate::path::wide;
use crate::shell::{IdList, id_list};

const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
/// 我們已經有的：Windows Terminal 的「在終端機開啟」。
const OURS: [&str; 1] = ["OpenTerminalHere"];
/// 子命令最多幾層、幾個。
const DEEPEST: usize = 3;
const MOST: usize = 100;

/// 資訊清單裡宣告的一個命令。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Declared {
    class: u128,
    verb: String,
    /// `*`、`.txt`、`Directory`、`Directory\Background`……
    types: Vec<String>,
}

/// 從一份資訊清單挑出右鍵命令；同一個類別的多個類型併在一起。
fn declared_in(manifest: &str, out: &mut Vec<Declared>) {
    let manifest = manifest.trim_start_matches('\u{feff}');
    let Ok(document) = roxmltree::Document::parse(manifest) else {
        return;
    };
    for menus in document
        .descendants()
        .filter(|n| n.tag_name().name() == "FileExplorerContextMenus")
    {
        for kind in menus
            .children()
            .filter(|n| n.tag_name().name() == "ItemType")
        {
            let Some(item_type) = kind.attribute("Type") else {
                continue;
            };
            for verb in kind.children().filter(|n| n.tag_name().name() == "Verb") {
                let class = verb
                    .attribute("Clsid")
                    .and_then(|c| GUID::try_from(c.trim_matches(['{', '}'])).ok());
                let Some(class) = class.map(|g| g.to_u128()) else {
                    continue;
                };
                match out.iter_mut().find(|d| d.class == class) {
                    Some(found) => found.types.push(item_type.to_owned()),
                    None => out.push(Declared {
                        class,
                        verb: verb.attribute("Id").unwrap_or_default().to_owned(),
                        types: vec![item_type.to_owned()],
                    }),
                }
            }
        }
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: 自己開的機碼，只關一次。
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// 這個使用者裝的套件各自的資料夾。
fn package_folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut key = HKEY::default();
    let path = wide(PACKAGES);
    // SAFETY: path 以 0 結尾；key 接收開啟的機碼。
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            None,
            KEY_READ,
            &mut key,
        )
    };
    if opened.is_err() {
        return out;
    }
    let key = Key(key);
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        // SAFETY: 緩衝區長度照傳。
        let next = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };
        if next.is_err() {
            break;
        }
        let mut folder = [0u16; 1024];
        let mut size = size_of_val(&folder) as u32;
        // SAFETY: name 以 0 結尾（列舉的結果）；輸出大小照傳。
        let read = unsafe {
            RegGetValueW(
                key.0,
                PCWSTR(name.as_ptr()),
                windows::core::w!("PackageRootFolder"),
                RRF_RT_REG_SZ,
                None,
                Some(folder.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if read.is_ok() {
            let end = folder.iter().position(|&c| c == 0).unwrap_or(0);
            out.push(PathBuf::from(String::from_utf16_lossy(&folder[..end])));
        }
    }
    out
}

/// 整台電腦宣告的命令；一個工作行程只讀一次。
fn declared() -> &'static [Declared] {
    static ALL: OnceLock<Vec<Declared>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut out = Vec::new();
        for folder in package_folders() {
            let Ok(text) = std::fs::read_to_string(folder.join("AppxManifest.xml")) else {
                continue;
            };
            if text.contains("FileExplorerContextMenus") {
                declared_in(&text, &mut out);
            }
        }
        out
    })
}

/// 選取裡的一項屬於哪些類型。
fn applies(types: &[String], item: Option<&Path>, folder: bool) -> bool {
    let has = |name: &str| types.iter().any(|t| t.eq_ignore_ascii_case(name));
    match item {
        None => has(r"Directory\Background"),
        Some(path) if path.parent().is_none() => has("Drive"),
        Some(_) if folder => has("Directory") || has("Folder"),
        Some(path) => {
            has("*")
                || path
                    .extension()
                    .is_some_and(|e| has(&format!(".{}", e.to_string_lossy())))
        }
    }
}

#[derive(Default)]
pub(crate) struct Modern {
    pub(crate) items: Vec<ShellItem>,
    /// 編號減掉起點就是位置。
    commands: Vec<IExplorerCommand>,
    selection: Option<IShellItemArray>,
}

/// 傳統選單裡出現過的動詞（套件命令在那裡的動詞是 `{類別}`）。
fn verbs(items: &[ShellItem], out: &mut Vec<String>) {
    for item in items {
        out.push(item.verb.to_ascii_uppercase());
        if let Some(children) = &item.children {
            verbs(children, out);
        }
    }
}

fn selection_of(query: &MenuQuery) -> Option<IShellItemArray> {
    let paths: Vec<&PathBuf> = if query.items.is_empty() {
        query.folder.iter().collect()
    } else {
        query.items.iter().collect()
    };
    let lists: Vec<IdList> = paths.iter().filter_map(|p| id_list(p).ok()).collect();
    if lists.len() != paths.len() || lists.is_empty() {
        return None;
    }
    let pointers: Vec<*const ITEMIDLIST> = lists.iter().map(|l| l.0.cast_const()).collect();
    // SAFETY: 清單活到呼叫結束；陣列會自己複製。
    unsafe { SHCreateShellItemArrayFromIDLists(&pointers) }.ok()
}

fn taken(text: PWSTR) -> String {
    // SAFETY: 命令用 CoTaskMemAlloc 給的字串，讀完放掉。
    unsafe {
        let out = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as _));
        out
    }
}

/// `檔案,編號` 或圖檔路徑。
fn icon(source: &str) -> Option<MenuImage> {
    let (file, index) = match source.rsplit_once(',') {
        Some((file, index)) => (file, index.trim().parse::<i32>().ok()?),
        None => (source, 0),
    };
    let file = Path::new(file.trim_matches('"'));
    if !file.is_absolute() {
        return None;
    }
    let image = file
        .extension()
        .is_some_and(|e| ["png", "ico"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    let read = if image {
        crate::thumbnail::load(file, 16, false).ok()?
    } else {
        let name = wide(file);
        let mut handle = HICON::default();
        // SAFETY: name 以 0 結尾；handle 接收新圖示，下面銷毀。
        unsafe {
            SHDefExtractIconW(PCWSTR(name.as_ptr()), index, 0, Some(&mut handle), None, 16)
                .ok()
                .ok()?;
            if handle.is_invalid() {
                return None;
            }
            let read = bitmap::from_icon(handle, 16);
            let _ = DestroyIcon(handle);
            read.ok()?
        }
    };
    Some(MenuImage {
        width: read.width,
        height: read.height,
        bgra: read.bgra.to_vec(),
    })
}

impl Modern {
    /// 適用於這個選取、傳統選單裡還沒有的命令。`first` 是編號起點。
    pub(crate) fn find(query: &MenuQuery, first: u32, classic: &[ShellItem]) -> Modern {
        let folders: Vec<bool> = query.items.iter().map(|p| p.is_dir()).collect();
        let mut present = Vec::new();
        verbs(classic, &mut present);
        let wanted: Vec<&Declared> = declared()
            .iter()
            .filter(|d| {
                if query.items.is_empty() {
                    applies(&d.types, None, false)
                } else {
                    query
                        .items
                        .iter()
                        .zip(&folders)
                        .all(|(p, &folder)| applies(&d.types, Some(p), folder))
                }
            })
            .filter(|d| !OURS.iter().any(|o| o.eq_ignore_ascii_case(&d.verb)))
            .filter(|d| {
                let class = format!("{{{:?}}}", GUID::from_u128(d.class)).to_ascii_uppercase();
                !present.contains(&class)
            })
            .collect();
        let mut out = Modern::default();
        if wanted.is_empty() {
            return out;
        }
        out.selection = selection_of(query);
        if out.selection.is_none() {
            return out;
        }
        for one in wanted {
            // SAFETY: 公開的 COM 啟動；套件的類別在它自己的代理行程裡跑。
            let command: Option<IExplorerCommand> =
                unsafe { CoCreateInstance(&GUID::from_u128(one.class), None, CLSCTX_ALL).ok() };
            if let Some(command) = command
                && let Some(item) = out.read(command, first, 0)
                // 有的程式兩種都登記：字完全一樣的不列第二次。
                && !classic.iter().any(|c| c.text == item.text)
            {
                out.items.push(item);
            }
        }
        out
    }

    fn read(&mut self, command: IExplorerCommand, first: u32, depth: usize) -> Option<ShellItem> {
        if self.commands.len() >= MOST {
            return None;
        }
        let selection = self.selection.clone()?;
        // SAFETY: 介面方法；回傳的字串由 `taken` 釋放。
        unsafe {
            let flags = command.GetFlags().unwrap_or(0);
            if flags & ECF_ISSEPARATOR.0 as u32 != 0 {
                return Some(ShellItem {
                    separator: true,
                    ..Default::default()
                });
            }
            let state = command.GetState(&selection, true).unwrap_or(0);
            if state & ECS_HIDDEN.0 as u32 != 0 {
                return None;
            }
            let text = super::classic::shown(&taken(command.GetTitle(&selection).ok()?));
            if text.is_empty() {
                return None;
            }
            let icon = command
                .GetIcon(&selection)
                .ok()
                .and_then(|p| icon(&taken(p)));
            let children = if flags & ECF_HASSUBCOMMANDS.0 as u32 != 0 {
                let mut children = Vec::new();
                if depth + 1 < DEEPEST
                    && let Ok(inner) = command.EnumSubCommands()
                {
                    loop {
                        let mut one = [None];
                        let mut got = 0;
                        if inner.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                            break;
                        }
                        let Some(sub) = one[0].take() else { break };
                        if let Some(item) = self.read(sub, first, depth + 1) {
                            children.push(item);
                        }
                        if children.len() >= MOST {
                            break;
                        }
                    }
                }
                let children = super::classic::tidy(children);
                if children.is_empty() {
                    return None;
                }
                Some(children)
            } else {
                None
            };
            let id = first + self.commands.len() as u32;
            self.commands.push(command);
            Some(ShellItem {
                id,
                text,
                icon,
                drawn: None,
                verb: String::new(),
                enabled: state & ECS_DISABLED.0 as u32 == 0,
                checked: state & (ECS_CHECKED.0 as u32) != 0,
                radio: state & ECS_RADIOCHECK.0 as u32 != 0 && state & ECS_CHECKBOX.0 as u32 == 0,
                separator: false,
                children,
            })
        }
    }

    pub(crate) fn invoke(&self, index: u32) -> Result<(), String> {
        let command = self
            .commands
            .get(index as usize)
            .ok_or(fm_core::t!(win::menu::no_such_item))?;
        let selection = self
            .selection
            .as_ref()
            .ok_or(fm_core::t!(win::menu::no_selection))?;
        // SAFETY: 同一批物件。
        unsafe { command.Invoke(selection, None) }
            .map_err(|e| fm_core::t!(win::menu::program_error(&e.message())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<?xml version="1.0"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:desktop4="http://schemas.microsoft.com/appx/manifest/desktop/windows10/4"
  xmlns:desktop5="http://schemas.microsoft.com/appx/manifest/desktop/windows10/5">
  <Applications><Application><Extensions>
    <desktop4:Extension Category="windows.fileExplorerContextMenus">
      <desktop4:FileExplorerContextMenus>
        <desktop5:ItemType Type="*">
          <desktop5:Verb Id="Edit" Clsid="{11111111-2222-3333-4444-555555555555}"/>
        </desktop5:ItemType>
        <desktop5:ItemType Type="Directory">
          <desktop5:Verb Id="Edit" Clsid="11111111-2222-3333-4444-555555555555"/>
        </desktop5:ItemType>
      </desktop4:FileExplorerContextMenus>
    </desktop4:Extension>
  </Extensions></Application></Applications>
</Package>"#;

    #[test]
    fn a_manifest_lists_each_class_once() {
        let mut found = Vec::new();
        declared_in(MANIFEST, &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].types, ["*", "Directory"]);
        assert_eq!(found[0].verb, "Edit");
        declared_in("not xml", &mut found);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn types_match_the_selection() {
        let types = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let file = Path::new(r"C:\a\b.TXT");
        assert!(applies(&types(&["*"]), Some(file), false));
        assert!(applies(&types(&[".txt"]), Some(file), false));
        assert!(!applies(&types(&[".png"]), Some(file), false));
        assert!(!applies(&types(&["*"]), Some(file), true));
        assert!(applies(&types(&["Directory"]), Some(file), true));
        assert!(applies(&types(&[r"Directory\Background"]), None, false));
        assert!(!applies(&types(&["Directory"]), None, false));
        assert!(applies(&types(&["Drive"]), Some(Path::new(r"D:\")), true));
    }
}
