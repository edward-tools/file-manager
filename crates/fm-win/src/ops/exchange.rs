//! Windows 的標準拖放：拖出去交給系統，拖進來由自己的 `IDropTarget` 接。
//!
//! GPUI 自己掛的那一個只收檔案清單、一律回「複製」，這裡換掉它。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use fm_core::drag::Keys;
use fm_core::external::{DropSink, Effect, Exchange, Offer};
use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, FORMATETC, IDataObject, STGMEDIUM, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE,
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::Shell::{
    CLSID_DragDropHelper, IDropTargetHelper, SHCreateDataObject, SHDoDragDrop,
};
use windows::core::{Ref, implement, w};

use super::{Shared, arrive, clipboard, incoming};

const MK_SHIFT: u32 = 0x4;
const MK_CONTROL: u32 = 0x8;

thread_local! {
    /// 自己正在把東西拖出去：拖回自己身上時，不用把內容另存。
    static OUTGOING: Cell<bool> = const { Cell::new(false) };
}

/// 一份放進記憶體的資料。
fn set(data: &IDataObject, format: u16, bytes: &[u8]) -> windows::core::Result<()> {
    let format = FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: 1,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: 配置 bytes.len() 後只寫這麼多；SetData 傳 true，成功後由資料物件釋放。
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let at = GlobalLock(memory);
        if at.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(memory);
        let mut medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        medium.u.hGlobal = memory;
        data.SetData(&format, &medium, true)
    }
}

/// 拖出去的資料：檔案清單，建議的做法是複製。
pub(super) fn data_object(paths: &[PathBuf]) -> windows::core::Result<IDataObject> {
    // SAFETY: 不給資料夾與項目：得到一個空的資料物件。
    let data: IDataObject = unsafe { SHCreateDataObject(None, None, None) }?;
    set(&data, CF_HDROP.0, &clipboard::drop_files(paths))?;
    // SAFETY: 固定的 0 結尾字串。
    let preferred = unsafe {
        windows::Win32::System::DataExchange::RegisterClipboardFormatW(w!("Preferred DropEffect"))
    };
    set(&data, preferred as u16, &DROPEFFECT_COPY.0.to_le_bytes())?;
    Ok(data)
}

#[implement(IDropTarget)]
pub(super) struct Target {
    shared: Arc<Shared>,
    window: HWND,
    sink: Rc<dyn DropSink>,
    /// 拖曳中那張小圖由系統畫。這個系統物件整個行程共用狀態，不能讓幾條執行緒同時用；
    /// `Target` 只掛在畫面那一條上，背景接收的執行緒不碰它。
    helper: Option<IDropTargetHelper>,
    offered: RefCell<Option<Offer>>,
    /// 拖曳中的是網頁連結時的網址。
    linked: RefCell<Option<String>>,
}

impl Target {
    pub(super) fn new(shared: Arc<Shared>, window: HWND, sink: Rc<dyn DropSink>) -> Self {
        // 沒有視窗（測試）就不建：沒地方畫，測試時也不會在桌面上冒出拖曳小圖。
        // SAFETY: 本執行緒已經 OleInitialize；建不起來只是沒有小圖。
        let helper = (!window.is_invalid())
            .then(|| unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) })
            .and_then(Result::ok);
        Self {
            shared,
            window,
            sink,
            helper,
            offered: RefCell::new(None),
            linked: RefCell::new(None),
        }
    }

    fn client(&self, at: &POINTL) -> POINT {
        let mut point = POINT { x: at.x, y: at.y };
        // SAFETY: point 是本地變數。
        let _ = unsafe { ScreenToClient(self.window, &mut point) };
        point
    }

    /// 這份資料裡有什麼；接不了的是 `None`。
    fn offer(data: &IDataObject) -> Option<Offer> {
        let paths = incoming::dropped_paths(data);
        if !paths.is_empty() {
            return Some(Offer {
                count: paths.len(),
                copy_only: false,
                paths,
            });
        }
        let items = incoming::described(data)?.ok()?;
        // 只數最上層。
        let mut top: Vec<_> = items.iter().filter_map(|i| i.name.first()).collect();
        top.sort();
        top.dedup();
        (!top.is_empty()).then(|| Offer {
            paths: Vec::new(),
            count: top.len(),
            copy_only: true,
        })
    }

    /// 連結放在這裡的回答；不是連結是 `None`。
    fn ask_link(&self, at: &POINTL, allowed: DROPEFFECT) -> Option<DROPEFFECT> {
        self.linked.borrow().as_ref()?;
        let point = self.client(at);
        if !self.sink.link_over(point.x, point.y) {
            return Some(DROPEFFECT_NONE);
        }
        // 瀏覽器常常只准「建立連結」。
        let wanted = [DROPEFFECT_COPY, DROPEFFECT_LINK];
        let found = wanted.into_iter().find(|w| allowed.0 & w.0 != 0);
        Some(found.unwrap_or(DROPEFFECT_NONE))
    }

    /// 問畫面在這裡會怎樣，再照來源允許的做法回答。
    /// 第二個值：這個地方是要把原來的檔案拿走（`Effect::Take`）。
    fn ask(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        allowed: DROPEFFECT,
    ) -> (DROPEFFECT, bool) {
        let offered = self.offered.borrow();
        let Some(offer) = offered.as_ref() else {
            return (DROPEFFECT_NONE, false);
        };
        let point = self.client(at);
        let wanted = self.sink.over(offer, point.x, point.y, keys_of(keys));
        let answer = match wanted {
            Effect::Move | Effect::Take if allowed.0 & DROPEFFECT_MOVE.0 != 0 => DROPEFFECT_MOVE,
            Effect::Move | Effect::Copy if allowed.0 & DROPEFFECT_COPY.0 != 0 => DROPEFFECT_COPY,
            _ => DROPEFFECT_NONE,
        };
        (answer, wanted == Effect::Take)
    }
}

fn keys_of(state: MODIFIERKEYS_FLAGS) -> Keys {
    Keys {
        ctrl: state.0 & MK_CONTROL != 0,
        shift: state.0 & MK_SHIFT != 0,
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let data = data.ok()?;
        *self.linked.borrow_mut() = incoming::link(data);
        *self.offered.borrow_mut() = match self.linked.borrow().is_some() {
            true => None,
            false => Target::offer(data),
        };
        // SAFETY: effect 是系統給的有效指標。
        let allowed = unsafe { *effect };
        let answer = match self.ask_link(at, allowed) {
            Some(answer) => answer,
            None => self.ask(keys, at, allowed).0,
        };
        if let Some(helper) = &self.helper {
            let point = POINT { x: at.x, y: at.y };
            // SAFETY: 參數在呼叫期間有效。
            let _ = unsafe { helper.DragEnter(self.window, data, &point, answer) };
        }
        // SAFETY: 同上。
        unsafe { *effect = answer };
        Ok(())
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: effect 是系統給的有效指標。
        let allowed = unsafe { *effect };
        let answer = match self.ask_link(at, allowed) {
            Some(answer) => answer,
            None => self.ask(keys, at, allowed).0,
        };
        if let Some(helper) = &self.helper {
            let point = POINT { x: at.x, y: at.y };
            // SAFETY: point 是本地變數。
            let _ = unsafe { helper.DragOver(&point, answer) };
        }
        // SAFETY: 同上。
        unsafe { *effect = answer };
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.offered.borrow_mut().take();
        self.linked.borrow_mut().take();
        if let Some(helper) = &self.helper {
            // SAFETY: 沒有參數。
            let _ = unsafe { helper.DragLeave() };
        }
        self.sink.leave();
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let data = data.ok()?;
        // SAFETY: effect 是系統給的有效指標。
        let allowed = unsafe { *effect };
        if let Some(answer) = self.ask_link(at, allowed) {
            if let Some(helper) = &self.helper {
                let point = POINT { x: at.x, y: at.y };
                // SAFETY: 參數在呼叫期間有效。
                let _ = unsafe { helper.Drop(data, &point, answer) };
            }
            // SAFETY: 同上。
            unsafe { *effect = answer };
            let url = self.linked.borrow_mut().take();
            if let Some(url) = url.filter(|_| answer != DROPEFFECT_NONE) {
                let point = self.client(at);
                self.sink.link_dropped(&url, point.x, point.y);
            }
            return Ok(());
        }
        let (answer, take) = self.ask(keys, at, allowed);
        if let Some(helper) = &self.helper {
            let point = POINT { x: at.x, y: at.y };
            // SAFETY: 參數在呼叫期間有效。
            let _ = unsafe { helper.Drop(data, &point, answer) };
        }
        // SAFETY: 同上。
        unsafe { *effect = DROPEFFECT_NONE };
        let Some(offer) = self.offered.borrow_mut().take() else {
            return Ok(());
        };
        if answer == DROPEFFECT_NONE {
            self.sink.leave();
            return Ok(());
        }
        let point = self.client(at);
        // 暫存資料夾裡的來源（按 Shift 也一樣）放下後可能就被清掉：先另存一份。
        let keep = !OUTGOING.get() && !take;
        let (content, wait) = match arrive::arrive(&self.shared, data, keep) {
            Ok(arrived) => (Ok(arrived.arrival), arrived.wait),
            Err(error) => (Err(error), None),
        };
        let mut keys = keys_of(keys);
        // 來源不准搬移時照複製做。
        if answer == DROPEFFECT_COPY {
            keys.shift = false;
        }
        let done = self.sink.dropped(&offer, point.x, point.y, keys, content);
        // 檔案開不完時：抄完才回來（來源才不會先刪掉），期間畫面照常重畫。
        if let Some(wait) = wait {
            arrive::wait_pumping(wait);
        }
        // 搬移由自己做（原檔由自己的引擎搬走），回「沒做」，來源才不會再刪一次。
        if done == Effect::Copy {
            // SAFETY: 同上。
            unsafe { *effect = DROPEFFECT_COPY };
        }
        Ok(())
    }
}

pub(super) struct Windows {
    pub(super) shared: Arc<Shared>,
}

impl Exchange for Windows {
    fn register(&self, window: isize, sink: Rc<dyn DropSink>) {
        let window = HWND(window as *mut _);
        let target: IDropTarget = Target::new(self.shared.clone(), window, sink).into();
        // SAFETY: window 是呼叫端自己的視窗，本執行緒已經 OleInitialize。
        unsafe {
            let _ = RevokeDragDrop(window);
            let _ = RegisterDragDrop(window, &target);
        }
    }

    fn drag_out(&self, window: isize, paths: &[PathBuf], copy_only: bool) -> Effect {
        let Ok(data) = data_object(paths) else {
            return Effect::None;
        };
        let allowed = match copy_only {
            true => DROPEFFECT_COPY,
            false => DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0),
        };
        OUTGOING.set(true);
        // SAFETY: 本執行緒的視窗與資料物件；期間自己跑訊息迴圈。
        let done = unsafe {
            // GPUI 按下時抓住了滑鼠，要先放掉。
            let _ = ReleaseCapture();
            SHDoDragDrop(Some(HWND(window as *mut _)), &data, None, allowed)
        };
        OUTGOING.set(false);
        match done {
            Ok(effect) if effect.0 & DROPEFFECT_MOVE.0 != 0 => Effect::Move,
            Ok(effect) if effect.0 & DROPEFFECT_COPY.0 != 0 => Effect::Copy,
            _ => Effect::None,
        }
    }
}

#[cfg(test)]
mod tests;
