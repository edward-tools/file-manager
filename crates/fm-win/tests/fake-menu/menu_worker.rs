//! 測試用的工作行程：跟 `fm.exe --shell-menu-worker` 同一套程式，
//! 只是處理常式換成這裡自己做的假選單——不載入任何外掛、不開任何別人的程式。
//!
//! 選到的第一個檔案叫什麼決定它怎麼出錯：`hang-*` 建選單時卡住、`crash-*` 建選單時當掉。
//!
//! 另外兩個用法：`--sleep 秒數`（當被開起來的子行程）、
//! `--host 資料夾 檔案`（當「檔案總管」：叫一個會卡住的命令，然後自己結束）。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use fm_core::shell_menu::{MenuQuery, ShellMenu};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, CreateSolidBrush, DIB_RGB_COLORS,
    DeleteObject, FillRect, HBITMAP,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT};
use windows::Win32::UI::Shell::{
    CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, GCS_VERBW, IContextMenu, IContextMenu_Impl,
    IContextMenu2_Impl, IContextMenu3, IContextMenu3_Impl,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, GetMenuItemCount, HMENU, InsertMenuItemW, MENUITEMINFOW,
    MF_BYPOSITION, MF_GRAYED, MF_OWNERDRAW, MF_POPUP, MF_SEPARATOR, MF_STRING, MFS_CHECKED,
    MFT_RADIOCHECK, MIIM_BITMAP, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING, RemoveMenu,
    WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM,
};
use windows::core::{Interface, PCWSTR, PSTR, PWSTR, implement, w};

/// 假選單各項的命令編號（相對於起點）。
const OPEN: u32 = 0;
const HARMLESS: u32 = 1;
const RADIO: u32 = 2;
const GRAY: u32 = 3;
const DRAWN: u32 = 4;
const INSIDE: u32 = 5;
const HANG: u32 = 6;
const CRASH: u32 = 7;
const CHILD: u32 = 8;
const FAIL: u32 = 9;

#[implement(IContextMenu3)]
struct Fake {
    submenu: std::cell::Cell<isize>,
    scenario: String,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// 16×16 的不透明紅色方塊。
fn red_square() -> HBITMAP {
    let header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 16,
            biHeight: -16,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: header 有效；bits 指向 16×16×4 位元組。
    unsafe {
        let bitmap = CreateDIBSection(None, &header, DIB_RGB_COLORS, &mut bits, None, 0)
            .expect("建不了點陣圖");
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), 16 * 16 * 4);
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[0, 0, 255, 255]);
        }
        bitmap
    }
}

impl IContextMenu_Impl for Fake_Impl {
    fn QueryContextMenu(
        &self,
        menu: HMENU,
        _index: u32,
        first: u32,
        _last: u32,
        _flags: u32,
    ) -> windows::core::HRESULT {
        if self.scenario.starts_with("hang-") {
            std::thread::sleep(Duration::from_secs(600));
        }
        if self.scenario.starts_with("crash-") {
            std::process::abort();
        }
        let id = |offset: u32| (first + offset) as usize;
        // SAFETY: 往剛建的選單加項目；字串在呼叫期間有效。
        unsafe {
            let add = |flags, id: usize, text: &str| {
                let text = wide(text);
                AppendMenuW(menu, flags, id, PCWSTR(text.as_ptr())).expect("加不了項目");
            };
            add(MF_STRING, id(OPEN), "假開啟(&O)");
            let mut text = wide("無害的動作(&A)\tCtrl+A");
            let item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_STRING | MIIM_BITMAP,
                wID: first + HARMLESS,
                dwTypeData: PWSTR(text.as_mut_ptr()),
                hbmpItem: red_square(),
                ..Default::default()
            };
            let at = GetMenuItemCount(Some(menu)) as u32;
            InsertMenuItemW(menu, at, true, &item).expect("加不了項目");
            add(MF_SEPARATOR, 0, "");
            add(MF_SEPARATOR, 0, "");
            let mut text = wide("單選");
            let item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_STRING | MIIM_FTYPE | MIIM_STATE,
                fType: MFT_RADIOCHECK,
                fState: MFS_CHECKED,
                wID: first + RADIO,
                dwTypeData: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            let at = GetMenuItemCount(Some(menu)) as u32;
            InsertMenuItemW(menu, at, true, &item).expect("加不了項目");
            add(MF_STRING | MF_GRAYED, id(GRAY), "停用的");
            AppendMenuW(menu, MF_OWNERDRAW, id(DRAWN), PCWSTR(7 as *const u16))
                .expect("加不了項目");
            // 子選單：先放一列「讀取中」，打開時才換成真的。
            let inside = CreatePopupMenu().expect("建不了子選單");
            AppendMenuW(inside, MF_STRING | MF_GRAYED, 0, w!("正在抓取…")).expect("加不了項目");
            self.submenu.set(inside.0 as isize);
            add(MF_POPUP, inside.0 as usize, "子選單");
            add(MF_STRING, id(HANG), "卡住");
            add(MF_STRING, id(CRASH), "當掉");
            add(MF_STRING, id(CHILD), "開子行程");
            add(MF_STRING, id(FAIL), "回報錯誤");
            add(MF_SEPARATOR, 0, "");
        }
        windows::core::HRESULT(10)
    }

    fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        // SAFETY: 呼叫端給的是 EX 結構。
        let info = unsafe { &*info.cast::<CMINVOKECOMMANDINFOEX>() };
        let offset = info.lpVerb.0 as usize as u32;
        // SAFETY: 呼叫端給的字串在呼叫期間有效。
        let folder = unsafe { info.lpDirectoryW.to_string() }.unwrap_or_default();
        let note = |name: &str, text: String| {
            let _ = std::fs::write(Path::new(&folder).join(name), text);
        };
        match offset {
            HANG => {
                note("hanging.txt", std::process::id().to_string());
                std::thread::sleep(Duration::from_secs(600));
            }
            CRASH => std::process::abort(),
            CHILD => {
                let me = std::env::current_exe().expect("找不到自己");
                let child = Command::new(me).args(["--sleep", "60"]).spawn()?;
                note(
                    "child.txt",
                    format!("{} {}", std::process::id(), child.id()),
                );
            }
            FAIL => return Err(windows::Win32::Foundation::E_FAIL.into()),
            _ => note(
                "invoked.txt",
                format!("{offset}|{folder}|{}", !info.hwnd.is_invalid()),
            ),
        }
        Ok(())
    }

    fn GetCommandString(
        &self,
        id: usize,
        kind: u32,
        _reserved: *const u32,
        name: PSTR,
        length: u32,
    ) -> windows::core::Result<()> {
        let verb = match id as u32 {
            OPEN => "open",
            HARMLESS => "fmtest.harmless",
            _ => return Err(windows::Win32::Foundation::E_NOTIMPL.into()),
        };
        if kind != GCS_VERBW {
            return Err(windows::Win32::Foundation::E_NOTIMPL.into());
        }
        let text = wide(verb);
        let count = text.len().min(length as usize);
        // SAFETY: 寬字元版本的緩衝區，長度以字元計。
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), name.0.cast::<u16>(), count) };
        Ok(())
    }
}

impl IContextMenu2_Impl for Fake_Impl {
    fn HandleMenuMsg(&self, message: u32, w: WPARAM, l: LPARAM) -> windows::core::Result<()> {
        let mut result = LRESULT(0);
        self.HandleMenuMsg2(message, w, l, &mut result)
    }
}

impl IContextMenu3_Impl for Fake_Impl {
    fn HandleMenuMsg2(
        &self,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _result: *mut LRESULT,
    ) -> windows::core::Result<()> {
        match message {
            WM_INITMENUPOPUP if wparam.0 as isize == self.submenu.get() => {
                let inside = HMENU(wparam.0 as *mut _);
                // SAFETY: 自己建的子選單。
                unsafe {
                    RemoveMenu(inside, 0, MF_BYPOSITION)?;
                    AppendMenuW(inside, MF_STRING, (1 + INSIDE) as usize, w!("裡面一"))?;
                }
            }
            WM_MEASUREITEM => {
                // SAFETY: 這個訊息的 lparam 是 MEASUREITEMSTRUCT。
                let measure = unsafe { &mut *(lparam.0 as *mut MEASUREITEMSTRUCT) };
                (measure.itemWidth, measure.itemHeight) = (120, 20);
            }
            WM_DRAWITEM => {
                // SAFETY: 這個訊息的 lparam 是 DRAWITEMSTRUCT。
                let draw = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
                // SAFETY: 畫在呼叫端給的 DC 上。
                unsafe {
                    let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x00FF_0000));
                    let mut area = draw.rcItem;
                    area.right = area.left + 40;
                    FillRect(draw.hDC, &area, brush);
                    let _ = DeleteObject(brush.into());
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn fake(query: &MenuQuery) -> Result<IContextMenu, String> {
    let scenario = query
        .items
        .first()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let menu: IContextMenu3 = Fake {
        submenu: Default::default(),
        scenario,
    }
    .into();
    menu.cast().map_err(|e| e.message())
}

/// 叫一個會卡住的命令，確定它在執行了就結束自己（工作行程不可以留下來）。
fn host(folder: PathBuf, file: PathBuf) {
    let me = std::env::current_exe().expect("找不到自己");
    let menu = fm_win::WindowsShellMenu::with(Some(me), Duration::from_secs(20), false);
    let entries = menu
        .query(MenuQuery {
            folder: Some(folder.clone()),
            items: vec![file],
            extended: false,
        })
        .recv_blocking()
        .expect("沒有回覆")
        .expect("讀不到清單");
    let _reply = menu.invoke(entries.token, HANG);
    let started = Instant::now();
    while !folder.join("hanging.txt").exists() && started.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::process::exit(0);
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|a| a.to_str()) {
        Some(a) if a == fm_win::SHELL_MENU_WORKER_ARG => {
            std::process::exit(fm_win::run_shell_menu_worker_with(Box::new(fake), false))
        }
        Some("--sleep") => std::thread::sleep(Duration::from_secs(
            args[1].to_string_lossy().parse().unwrap_or(0),
        )),
        Some("--host") => host(args[1].clone().into(), args[2].clone().into()),
        _ => {}
    }
}
