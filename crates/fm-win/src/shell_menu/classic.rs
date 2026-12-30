//! 傳統的右鍵處理常式（`IContextMenu`／2／3）：建一個 HMENU，把它讀成資料。
//!
//! 只在工作行程裡執行：這些呼叫會跑別人的 DLL。

use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fm_core::shell_menu::{MenuImage, MenuQuery, ShellItem};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, COLOR_MENU, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, FillRect, GdiFlush, GetSysColorBrush, HBITMAP, SelectObject,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODA_DRAWENTIRE, ODT_MENU};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_EXTENDEDVERBS, CMF_NORMAL, GCS_HELPTEXTW, GCS_VERBA, GCS_VERBW, IContextMenu,
    IContextMenu2, IContextMenu3, IShellExtInit, IShellFolder, SHBindToObject, SHBindToParent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemInfoW, HMENU, MENUITEMINFOW,
    MFS_CHECKED, MFS_DISABLED, MFT_OWNERDRAW, MFT_RADIOCHECK, MFT_SEPARATOR, MIIM_BITMAP,
    MIIM_DATA, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING, MIIM_SUBMENU, WM_DRAWITEM,
    WM_INITMENUPOPUP, WM_MEASUREITEM,
};
use windows::core::{GUID, Interface, PCWSTR, PSTR};

use crate::bitmap::{self, OwnedBitmap};
use crate::shell::{IdList, id_list};

/// 處理常式拿到的命令編號範圍。
pub(crate) const FIRST: u32 = 1;
const LAST: u32 = 0x6FFF;
/// 子選單最多幾層、整份最多幾項：壞掉的外掛可能一直長。
const DEEPEST: usize = 4;
const MOST_ITEMS: usize = 600;

/// 子選單延遲填入最多等這麼久。
const FILL_LIMIT: Duration = Duration::from_millis(600);
/// 一項的圖最大邊長。
const ICON_LIMIT: u32 = 64;

/// 我們選單上已經有的系統動詞（不分大小寫，整個相同才算）。
const OURS: [&str; 16] = [
    // 「設成桌布」與「解壓縮」。
    "setdesktopwallpaper",
    "extract",
    "open",
    "openas",
    "runas",
    "cut",
    "copy",
    "paste",
    "delete",
    "rename",
    "properties",
    "link",
    "opennewtab",
    "opennewwindow",
    "copyaspath",
    "newfolder",
];

pub(crate) fn is_ours(verb: &str) -> bool {
    OURS.iter().any(|ours| ours.eq_ignore_ascii_case(verb))
}

/// 這個選取在 Windows 的處理常式。
pub(crate) fn shell_menu(query: &MenuQuery) -> Result<IContextMenu, String> {
    let said = |e: windows::core::Error| fm_core::t!(win::menu::refused(&e.message()));
    if query.items.is_empty() {
        let folder: &PathBuf = query
            .folder
            .as_ref()
            .ok_or(fm_core::t!(win::menu::no_folder))?;
        let list = id_list(folder).map_err(|e| e.message)?;
        // SAFETY: list 是有效的清單；桌面當起點。
        let folder: IShellFolder =
            unsafe { SHBindToObject(None, list.0.cast_const(), None) }.map_err(said)?;
        // SAFETY: 沒有擁有者視窗。
        return unsafe { folder.CreateViewObject::<IContextMenu>(HWND::default()) }.map_err(said);
    }
    let lists: Vec<IdList> = query
        .items
        .iter()
        .map(|p| id_list(p).map_err(|e| e.message))
        .collect::<Result<_, _>>()?;
    let mut parent: Option<IShellFolder> = None;
    let mut children = Vec::with_capacity(lists.len());
    for list in &lists {
        let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: child 指向 list 裡面最後一段，list 活到函式結束。
        let folder: IShellFolder =
            unsafe { SHBindToParent(list.0.cast_const(), Some(&mut child)) }.map_err(said)?;
        parent.get_or_insert(folder);
        children.push(child.cast_const());
    }
    let parent = parent.ok_or(fm_core::t!(win::menu::no_item))?;
    // SAFETY: children 指到的清單活著；處理常式會自己複製。
    unsafe { parent.GetUIObjectOf::<IContextMenu>(HWND::default(), &children, None) }.map_err(said)
}

/// 一份建好的選單。活著的時候命令編號才有效。
pub(crate) struct Classic {
    pub(crate) menu: IContextMenu,
    second: Option<IContextMenu2>,
    third: Option<IContextMenu3>,
    root: HMENU,
}

impl Drop for Classic {
    fn drop(&mut self) {
        // SAFETY: 自己建的選單，只銷毀一次（子選單跟著銷毀）。
        let _ = unsafe { DestroyMenu(self.root) };
    }
}

/// 讀的時候累積的東西。
#[derive(Default)]
struct Reading {
    items: usize,
    unreadable: u32,
}

impl Classic {
    pub(crate) fn build(menu: IContextMenu, extended: bool) -> Result<Classic, String> {
        // SAFETY: 沒有參數。
        let root = unsafe { CreatePopupMenu() }.map_err(|e| e.message())?;
        let classic = Classic {
            second: menu.cast().ok(),
            third: menu.cast().ok(),
            menu,
            root,
        };
        let flags = if extended {
            CMF_NORMAL | CMF_EXTENDEDVERBS
        } else {
            CMF_NORMAL
        };
        // SAFETY: root 是空的選單。
        let result = unsafe {
            classic
                .menu
                .QueryContextMenu(classic.root, 0, FIRST, LAST, flags)
        };
        result.ok().map_err(|e| e.message())?;
        Ok(classic)
    }

    /// 整份讀出來。`keep_ours` 給探查與測試用：不去掉我們已經有的。
    /// 回傳項目與讀不出來的數目。
    pub(crate) fn read(&self, keep_ours: bool) -> (Vec<ShellItem>, u32) {
        let mut reading = Reading::default();
        self.open_popup(self.root, 0);
        let items = self.level(self.root, 0, keep_ours, &mut reading);
        (items, reading.unreadable)
    }

    fn message(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> bool {
        let mut result = LRESULT(0);
        // SAFETY: 傳給處理常式的結構由呼叫端保持有效。
        unsafe {
            if let Some(third) = &self.third {
                third
                    .HandleMenuMsg2(message, wparam, lparam, Some(&mut result))
                    .is_ok()
            } else if let Some(second) = &self.second {
                second.HandleMenuMsg(message, wparam, lparam).is_ok()
            } else {
                false
            }
        }
    }

    /// 告訴處理常式子選單要打開了：很多項目這時候才填進去。
    fn open_popup(&self, popup: HMENU, position: u32) {
        self.message(
            WM_INITMENUPOPUP,
            WPARAM(popup.0 as usize),
            LPARAM(position as isize),
        );
        settle(popup);
    }

    fn text_of(&self, offset: u32, kind: u32) -> Option<String> {
        let mut buffer = [0u16; 1024];
        // SAFETY: 緩衝區長度照傳（寬字元版本以字元計）。
        unsafe {
            self.menu.GetCommandString(
                offset as usize,
                kind,
                None,
                PSTR(buffer.as_mut_ptr().cast()),
                (buffer.len() - 1) as u32,
            )
        }
        .ok()?;
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(0);
        (end > 0).then(|| String::from_utf16_lossy(&buffer[..end]))
    }

    fn verb(&self, offset: u32) -> String {
        if let Some(verb) = self.text_of(offset, GCS_VERBW) {
            return verb;
        }
        // 只支援 ANSI 的舊外掛。
        let mut buffer = [0u8; 260];
        // SAFETY: 緩衝區長度照傳。
        let got = unsafe {
            self.menu.GetCommandString(
                offset as usize,
                GCS_VERBA,
                None,
                PSTR(buffer.as_mut_ptr()),
                (buffer.len() - 1) as u32,
            )
        };
        if got.is_err() {
            return String::new();
        }
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf8_lossy(&buffer[..end]).into_owned()
    }

    fn level(
        &self,
        popup: HMENU,
        depth: usize,
        keep_ours: bool,
        reading: &mut Reading,
    ) -> Vec<ShellItem> {
        let mut out = Vec::new();
        // SAFETY: popup 是這份選單或它的子選單。
        let count = unsafe { GetMenuItemCount(Some(popup)) }.max(0) as u32;
        for position in 0..count {
            if reading.items >= MOST_ITEMS {
                break;
            }
            let mut text = [0u16; 512];
            let mut info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE
                    | MIIM_STATE
                    | MIIM_ID
                    | MIIM_SUBMENU
                    | MIIM_STRING
                    | MIIM_BITMAP
                    | MIIM_DATA,
                dwTypeData: windows::core::PWSTR(text.as_mut_ptr()),
                cch: (text.len() - 1) as u32,
                ..Default::default()
            };
            // SAFETY: info 與 text 在呼叫期間有效。
            if unsafe { GetMenuItemInfoW(popup, position, true, &mut info) }.is_err() {
                continue;
            }
            if info.fType.contains(MFT_SEPARATOR) {
                out.push(ShellItem {
                    separator: true,
                    ..Default::default()
                });
                continue;
            }
            let owner_drawn = info.fType.contains(MFT_OWNERDRAW);
            let offset = info.wID.checked_sub(FIRST).filter(|_| info.wID <= LAST);
            let children_menu = (!info.hSubMenu.is_invalid()).then_some(info.hSubMenu);
            let verb = offset.map(|o| self.verb(o)).unwrap_or_default();
            if !keep_ours && is_ours(&verb) {
                continue;
            }
            // 自己畫的項目，`dwTypeData` 不是字。
            let mut label = if owner_drawn {
                String::new()
            } else {
                let end = text.iter().position(|&c| c == 0).unwrap_or(0);
                shown(&String::from_utf16_lossy(&text[..end]))
            };
            let mut drawn = None;
            if label.is_empty() {
                drawn = self.draw(popup, &info, position);
                label = offset
                    .and_then(|o| self.text_of(o, GCS_HELPTEXTW))
                    .unwrap_or_else(|| verb.clone());
            }
            let children = match children_menu {
                Some(sub) if depth + 1 < DEEPEST => {
                    self.open_popup(sub, position);
                    let inner = self.level(sub, depth + 1, keep_ours, reading);
                    // 只剩分隔線或整個空了：沒有東西可以給。
                    Some(tidy(inner))
                }
                Some(_) => Some(Vec::new()),
                None => None,
            };
            if children.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            if label.is_empty() && drawn.is_none() {
                reading.unreadable += 1;
                continue;
            }
            // 沒有子選單、編號又不在我們給的範圍：按了也叫不動。
            if children.is_none() && offset.is_none() {
                reading.unreadable += 1;
                continue;
            }
            reading.items += 1;
            out.push(ShellItem {
                id: offset.unwrap_or(u32::MAX),
                text: label,
                icon: icon(info.hbmpItem).or_else(|| self.callback_icon(popup, &info, position)),
                drawn,
                verb,
                enabled: info.fState.0 & MFS_DISABLED.0 == 0,
                checked: info.fState.0 & MFS_CHECKED.0 != 0,
                radio: info.fType.contains(MFT_RADIOCHECK),
                separator: false,
                children,
            });
        }
        tidy(out)
    }

    /// 要多大，讓處理常式自己畫一次，把結果拿回來。
    fn paint(
        &self,
        popup: HMENU,
        info: &MENUITEMINFOW,
        largest: (u32, u32),
        icon_only: bool,
    ) -> Option<MenuImage> {
        let mut measure = MEASUREITEMSTRUCT {
            CtlType: ODT_MENU,
            itemID: info.wID,
            itemData: info.dwItemData,
            ..Default::default()
        };
        if !self.message(
            WM_MEASUREITEM,
            WPARAM(0),
            LPARAM((&raw mut measure) as isize),
        ) {
            return None;
        }
        let width = if icon_only {
            measure.itemWidth.clamp(16, largest.0)
        } else {
            (measure.itemWidth + 24).min(largest.0)
        };
        let height = measure.itemHeight.clamp(16, largest.1);
        if width == 0 {
            return None;
        }
        let header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: header 有效；bits 由系統填入。
        let section = OwnedBitmap(
            unsafe { CreateDIBSection(None, &header, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?,
        );
        // SAFETY: 自己的記憶體 DC，用完刪掉。
        unsafe {
            let dc = CreateCompatibleDC(None);
            let previous = SelectObject(dc, section.0.into());
            let area = RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            FillRect(dc, &area, GetSysColorBrush(COLOR_MENU));
            let mut draw = DRAWITEMSTRUCT {
                CtlType: ODT_MENU,
                itemID: info.wID,
                itemAction: ODA_DRAWENTIRE,
                hwndItem: HWND(popup.0),
                hDC: dc,
                rcItem: area,
                itemData: info.dwItemData,
                ..Default::default()
            };
            let done = self.message(WM_DRAWITEM, WPARAM(0), LPARAM((&raw mut draw) as isize));
            let _ = GdiFlush();
            let mut pixels =
                std::slice::from_raw_parts(bits.cast::<u8>(), width as usize * height as usize * 4)
                    .to_vec();
            SelectObject(dc, previous);
            let _ = DeleteDC(dc);
            if !done {
                return None;
            }
            // 底色就是沒畫到的地方；畫圖示時讓它透明。
            let ground = pixels[..4].to_vec();
            for pixel in pixels.as_chunks_mut::<4>().0 {
                if icon_only && pixel[..3] == ground[..3] {
                    pixel.fill(0);
                } else {
                    pixel[3] = 255;
                }
            }
            Some(MenuImage {
                width,
                height,
                bgra: pixels,
            })
        }
    }

    /// 整列自己畫的項目。
    fn draw(&self, popup: HMENU, info: &MENUITEMINFOW, _position: u32) -> Option<MenuImage> {
        if !info.fType.contains(MFT_OWNERDRAW) {
            return None;
        }
        self.paint(popup, info, (480, 40), false)
    }

    /// `HBMMENU_CALLBACK`：圖示要請處理常式畫。
    fn callback_icon(
        &self,
        popup: HMENU,
        info: &MENUITEMINFOW,
        _position: u32,
    ) -> Option<MenuImage> {
        if info.hbmpItem.0 as isize != -1 {
            return None;
        }
        self.paint(popup, info, (ICON_LIMIT, ICON_LIMIT), true)
    }
}

/// 有些子選單先放一列「正在抓取…」或空白列，再用訊息把內容補上：等它換掉。
fn settle(popup: HMENU) {
    let started = Instant::now();
    while started.elapsed() < FILL_LIMIT && is_placeholder(popup) {
        crate::shell_menu::worker::pump(Duration::from_millis(10));
    }
}

fn is_placeholder(popup: HMENU) -> bool {
    // SAFETY: popup 是這份選單的子選單。
    if unsafe { GetMenuItemCount(Some(popup)) } != 1 {
        return false;
    }
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE | MIIM_STATE | MIIM_SUBMENU | MIIM_STRING,
        ..Default::default()
    };
    // SAFETY: info 在呼叫期間有效。
    unsafe { GetMenuItemInfoW(popup, 0, true, &mut info) }.is_ok()
        && !info.fType.contains(MFT_SEPARATOR)
        && info.hSubMenu.is_invalid()
        // 停用的一列，或還沒有字的一列。`cch` 是字的長度（沒給緩衝區時）。
        && (info.fState.0 & MFS_DISABLED.0 != 0
            || (info.cch == 0 && !info.fType.contains(MFT_OWNERDRAW)))
}

/// Windows 自己的「傳送到」處理常式（我們的選單已經有「傳送到」）。
const SEND_TO: GUID = GUID::from_u128(0x7ba4c740_9e81_11cf_99d3_00aa004ae837);

/// 這個處理常式在這個選取上放的那一列叫什麼：單獨叫它建一次，不靠翻譯或猜字。
pub(crate) fn send_to_label(items: &[PathBuf]) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let data = crate::shell::data_object(items).ok()?;
    // SAFETY: Windows 內建的元件；選單用完由 Classic 銷毀。
    let menu: IContextMenu = unsafe {
        let init: IShellExtInit = CoCreateInstance(&SEND_TO, None, CLSCTX_INPROC_SERVER).ok()?;
        init.Initialize(None, &data, None).ok()?;
        init.cast().ok()?
    };
    // 只看第一層的字：裡面填了什麼不重要。
    let alone = Classic::build(menu, false).ok()?;
    // SAFETY: 剛建好的選單。
    let count = unsafe { GetMenuItemCount(Some(alone.root)) }.max(0) as u32;
    (0..count).find_map(|position| {
        let mut text = [0u16; 256];
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_SUBMENU | MIIM_STRING,
            dwTypeData: windows::core::PWSTR(text.as_mut_ptr()),
            cch: (text.len() - 1) as u32,
            ..Default::default()
        };
        // SAFETY: info 與 text 在呼叫期間有效。
        unsafe { GetMenuItemInfoW(alone.root, position, true, &mut info) }.ok()?;
        if info.hSubMenu.is_invalid() {
            return None;
        }
        let end = text.iter().position(|&c| c == 0).unwrap_or(0);
        Some(shown(&String::from_utf16_lossy(&text[..end])))
    })
}

/// 項目帶的點陣圖。1～11 與 -1 是系統的特殊值，不是圖。
fn icon(handle: HBITMAP) -> Option<MenuImage> {
    let value = handle.0 as isize;
    if (-1..=11).contains(&value) {
        return None;
    }
    // 圖是處理常式的，不可以刪。
    let borrowed = ManuallyDrop::new(OwnedBitmap(handle));
    let read = bitmap::from_hbitmap(&borrowed).ok()?;
    (read.width <= ICON_LIMIT && read.height <= ICON_LIMIT).then(|| MenuImage {
        width: read.width,
        height: read.height,
        bgra: read.bgra.to_vec(),
    })
}

/// 去掉記憶鍵的 `&`（`&&` 是真的 `&`）；定位字元後面的快速鍵說明另外拿掉。
pub(crate) fn shown(raw: &str) -> String {
    let raw = raw.split('\t').next().unwrap_or_default();
    let mut out = String::with_capacity(raw.len());
    let mut characters = raw.chars().peekable();
    while let Some(c) = characters.next() {
        if c == '&' {
            if characters.peek() == Some(&'&') {
                out.push('&');
                characters.next();
            }
        } else {
            out.push(c);
        }
    }
    out.trim().to_owned()
}

/// 去掉開頭、結尾與連續的分隔線。
pub(crate) fn tidy(items: Vec<ShellItem>) -> Vec<ShellItem> {
    let mut out: Vec<ShellItem> = Vec::with_capacity(items.len());
    for item in items {
        if item.separator && out.last().is_none_or(|last| last.separator) {
            continue;
        }
        out.push(item);
    }
    if out.last().is_some_and(|last| last.separator) {
        out.pop();
    }
    out
}

/// 動詞的字串版本（給命令用）。
pub(crate) fn resource(offset: u32) -> PCWSTR {
    PCWSTR(offset as usize as *const u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mnemonics_and_accelerators_are_removed() {
        assert_eq!(shown("開啟(&O)\tCtrl+O"), "開啟(O)");
        assert_eq!(shown("A && B"), "A & B");
    }

    #[test]
    fn only_exact_verbs_count_as_ours() {
        assert!(is_ours("Open"));
        assert!(is_ours("copyaspath"));
        for other in [
            "",
            "openwith",
            "opencontaining",
            "edit",
            "print",
            "pintohome",
        ] {
            assert!(!is_ours(other), "{other}");
        }
    }

    #[test]
    fn separators_never_lead_trail_or_repeat() {
        let line = ShellItem {
            separator: true,
            ..Default::default()
        };
        let word = ShellItem {
            text: "a".into(),
            ..Default::default()
        };
        let got = tidy(vec![
            line.clone(),
            word.clone(),
            line.clone(),
            line.clone(),
            word.clone(),
            line,
        ]);
        assert_eq!(got.len(), 3);
        assert!(got[1].separator);
    }
}
